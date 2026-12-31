use pdf_writer::{Chunk, Finish, Name, Pdf, Ref, Str, TextStr};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};
use xmp_writer::{RenditionClass, XmpWriter};

use crate::configure::{PdfVersion, ValidationError};
use crate::error::KrillaResult;
use crate::interchange::metadata::Metadata;
use crate::metadata::PageLayout;
use crate::serialize::SerializeContext;
use crate::util::{stable_hash_base64, Deferred};

type DChunk = Deferred<Chunk>;

/// Collects all chunks that we create while building
/// the PDF and then writes them out in an orderly manner.
pub(crate) struct ChunkContainer {
    pub(crate) streams: StreamChunks,
    pub(crate) mixed: MixedChunks,
    pub(crate) metadata: Option<Metadata>,
    pub(crate) non_stream: NonStreamChunks,
}

pub(crate) struct StreamChunks {
    pub(crate) fonts: Vec<Chunk>,
    pub(crate) shading_functions: Vec<Chunk>,
    pub(crate) patterns: Vec<Chunk>,
    pub(crate) pages: Vec<DChunk>,
    pub(crate) embedded_files: Vec<Chunk>,
    pub(crate) icc_profiles: Vec<Chunk>,
    pub(crate) x_objects: Vec<Chunk>,
    pub(crate) images: Vec<Deferred<KrillaResult<Chunk>>>,
}

pub(crate) struct MixedChunks {
    pub(crate) embedded_pdfs: Vec<Deferred<KrillaResult<EmbeddedPdfChunk>>>,
}

pub(crate) struct NonStreamChunks {
    pub(crate) page_tree: Option<(Ref, Chunk)>,
    pub(crate) outline: Option<(Ref, Chunk)>,
    pub(crate) page_label_tree: Option<(Ref, Chunk)>,
    pub(crate) destination_profiles: Option<(Ref, Chunk)>,
    pub(crate) struct_tree_root: Option<(Ref, Chunk)>,
    pub(crate) struct_elements: Option<Chunk>,
    pub(crate) page_labels: Chunk,
    pub(crate) annotations: Chunk,
    pub(crate) color_spaces: Chunk,
    pub(crate) destinations: Chunk,
    pub(crate) ext_g_states: Chunk,
    pub(crate) resource_dictionaries: Chunk,
    pub(crate) masks: Chunk,
    pub(crate) fonts: Chunk,
    pub(crate) shading_functions: Chunk,
    pub(crate) patterns: Chunk,
    pub(crate) pages: Chunk,
    pub(crate) embedded_files: Chunk,
    pub(crate) optional_content: Chunk,
}

impl ChunkContainer {
    pub(crate) fn new(sc: &SerializeContext) -> Self {
        Self {
            streams: StreamChunks {
                fonts: vec![],
                shading_functions: vec![],
                patterns: vec![],
                pages: vec![],
                embedded_files: vec![],
                icc_profiles: vec![],
                x_objects: vec![],
                images: vec![],
            },
            mixed: MixedChunks {
                embedded_pdfs: vec![],
            },
            metadata: None,
            non_stream: NonStreamChunks {
                page_tree: None,
                outline: None,
                page_label_tree: None,
                destination_profiles: None,
                struct_tree_root: None,
                struct_elements: None,
                page_labels: sc.new_chunk(),
                annotations: sc.new_chunk(),
                color_spaces: sc.new_chunk(),
                destinations: sc.new_chunk(),
                ext_g_states: sc.new_chunk(),
                resource_dictionaries: sc.new_chunk(),
                masks: sc.new_chunk(),
                fonts: sc.new_chunk(),
                shading_functions: sc.new_chunk(),
                patterns: sc.new_chunk(),
                pages: sc.new_chunk(),
                embedded_files: sc.new_chunk(),
                optional_content: sc.new_chunk(),
            },
        }
    }

    /// Moves all chunks out, in the order they are written to the PDF. The containers stay behind
    /// empty, and the root references of `non_stream` stay in place for the document catalog.
    fn take_sources(&mut self) -> Vec<ChunkSource> {
        let non_stream = &mut self.non_stream;
        let mut sources = vec![];

        let rooted = [
            &mut non_stream.page_tree,
            &mut non_stream.outline,
            &mut non_stream.page_label_tree,
            &mut non_stream.destination_profiles,
            &mut non_stream.struct_tree_root,
        ];
        sources.extend(
            rooted
                .into_iter()
                .flatten()
                .map(|(_, chunk)| ChunkSource::Chunk(take_chunk(chunk))),
        );
        sources.extend(non_stream.struct_elements.take().map(ChunkSource::Chunk));

        let plain = [
            &mut non_stream.page_labels,
            &mut non_stream.annotations,
            &mut non_stream.color_spaces,
            &mut non_stream.destinations,
            &mut non_stream.ext_g_states,
            &mut non_stream.resource_dictionaries,
            &mut non_stream.masks,
            &mut non_stream.fonts,
            &mut non_stream.shading_functions,
            &mut non_stream.patterns,
            &mut non_stream.pages,
            &mut non_stream.embedded_files,
            &mut non_stream.optional_content,
        ];
        sources.extend(
            plain
                .into_iter()
                .map(|chunk| ChunkSource::Chunk(take_chunk(chunk))),
        );

        let embedded_pdfs = std::mem::take(&mut self.mixed.embedded_pdfs);
        sources.extend(embedded_pdfs.into_iter().map(ChunkSource::EmbeddedPdf));

        let streams = &mut self.streams;
        for chunks in [
            &mut streams.fonts,
            &mut streams.shading_functions,
            &mut streams.patterns,
        ] {
            sources.extend(std::mem::take(chunks).into_iter().map(ChunkSource::Chunk));
        }
        let pages = std::mem::take(&mut streams.pages);
        sources.extend(pages.into_iter().map(ChunkSource::Page));
        for chunks in [
            &mut streams.embedded_files,
            &mut streams.icc_profiles,
            &mut streams.x_objects,
        ] {
            sources.extend(std::mem::take(chunks).into_iter().map(ChunkSource::Chunk));
        }
        let images = std::mem::take(&mut streams.images);
        sources.extend(images.into_iter().map(ChunkSource::Image));

        sources
    }

    pub(crate) fn finish(mut self, sc: &mut SerializeContext) -> KrillaResult<Pdf> {
        let has_embedded_files = self.non_stream.embedded_files.len() != 0;
        let sources = self.take_sources();

        let mut remapped_ref = Ref::new(1);
        let mut remapper = HashMap::new();

        // Allows us to estimate the capacity we will need for the new PDF.
        let mut chunks_byte_len = 0;

        // This traverses the chunks in the order that we will write them to the PDF and assigns new
        // references as we go. This gives us the advantage that the PDF will be numbered with
        // monotonically increasing numbers, which, while it is not a strict requirement for a valid
        // PDF, makes it a lot cleaner and might make implementing features like object streams
        // easier down the road.
        //
        // It also allows us to estimate the capacity we will need for the new PDF.
        for source in &sources {
            source.visit(sc, &mut |chunk| {
                for object_ref in chunk.refs() {
                    let existing = remapper.insert(object_ref, remapped_ref.bump());
                    debug_assert!(existing.is_none());
                }
                chunks_byte_len += chunk.len();
            })?;
        }

        // Chunk length is not an exact number because the length might change as we renumber,
        // so we add a bit of a padding by multiplying with 1.1. The 200 is additional padding
        // for the document catalog. This hopefully allows us to avoid re-alloactions in the general
        // case, and thus give us better performance.
        let capacity = (chunks_byte_len as f32 * 1.1 + 200.0) as usize;
        let mut pdf = sc.new_pdf_with_capacity(capacity);
        sc.serialize_settings().pdf_version().set_version(&mut pdf);

        if sc.serialize_settings().ascii_compatible
            && !sc
                .serialize_settings()
                .validators()
                .requires_binary_header()
        {
            pdf.set_binary_marker(b"AAAA")
        }

        write_chunks(sources, sc, &mut pdf, &remapper)?;

        let missing_title = self.metadata.as_ref().is_none_or(|m| m.title.is_none());

        if missing_title {
            sc.register_validation_error(ValidationError::NoDocumentTitle);
        }

        // Write the PDF document info metadata, also without metadata when print markers need it.
        let no_metadata = Metadata::default();
        self.metadata
            .as_ref()
            .unwrap_or(&no_metadata)
            .serialize_document_info(&mut remapped_ref, &mut pdf, &sc.serialize_settings());

        let instance_id = stable_hash_base64(pdf.as_bytes());

        let document_id = if let Some(metadata) = &self.metadata {
            if let Some(document_id) = &metadata.document_id {
                stable_hash_base64(&(sc.serialize_settings().pdf_version().as_str(), document_id))
            } else if metadata.title.is_some() && metadata.authors.is_some() {
                stable_hash_base64(&(
                    sc.serialize_settings().pdf_version().as_str(),
                    &metadata.title,
                    &metadata.authors,
                ))
            } else {
                instance_id.clone()
            }
        } else {
            instance_id.clone()
        };

        let mut xmp = XmpWriter::new();
        if let Some(metadata) = &self.metadata {
            metadata.serialize_xmp_metadata(&mut xmp, sc, &instance_id);
        }

        let settings = sc.serialize_settings();
        let validators = settings.validators();
        validators.write_xmp(&mut xmp);
        settings.write_print_xmp(&mut xmp);

        xmp.num_pages(sc.page_infos().len() as u32);
        xmp.format("application/pdf");
        xmp.instance_id(&instance_id);
        xmp.document_id(&document_id);
        pdf.set_file_id((
            document_id.as_bytes().to_vec(),
            instance_id.as_bytes().to_vec(),
        ));

        // PdfCraft patch: a document written here is the master rendition, not a proof copy.
        // `xmpMM:RenditionClass` says which rendition a file is (XMP Part 2, Media Management):
        // `default` is the master, `proof` a proof copy. Writing `proof` on every file told a
        // prepress system that a print deliverable was a proof, and PDF/X output carries it
        // (storytold/designcraft#1207).
        xmp.rendition_class(RenditionClass::Default);
        sc.serialize_settings().pdf_version().write_xmp(&mut xmp);

        let named_destinations = sc.global_objects.named_destinations.take();
        let embedded_files = sc.global_objects.embedded_files.take();

        // We only write a catalog if a page tree exists. Every valid PDF must have one
        // and krilla ensures that there always is one, but for snapshot tests, it can be
        // useful to not write a document catalog if we don't actually need it for the test.
        if self.non_stream.page_tree.is_some()
            || self.non_stream.outline.is_some()
            || self.non_stream.page_label_tree.is_some()
            || self.non_stream.destination_profiles.is_some()
            || self.non_stream.struct_tree_root.is_some()
        {
            let meta_ref = if sc.serialize_settings().xmp_metadata {
                let meta_ref = remapped_ref.bump();
                let xmp_buf = xmp.finish(None);
                pdf.stream(meta_ref, xmp_buf.as_bytes())
                    .pair(Name(b"Type"), Name(b"Metadata"))
                    .pair(Name(b"Subtype"), Name(b"XML"));
                Some(meta_ref)
            } else {
                None
            };

            let catalog_ref = remapped_ref.bump();

            let mut catalog = pdf.catalog(catalog_ref);

            if let Some(pt) = &self.non_stream.page_tree {
                catalog.pages(remapper[&pt.0]);
            }

            if let Some(meta_ref) = meta_ref {
                catalog.metadata(meta_ref);
            }

            if let Some(pl) = &self.non_stream.page_label_tree {
                catalog.pair(Name(b"PageLabels"), remapper[&pl.0]);
            }

            if let Some(oi) = &self.non_stream.destination_profiles {
                catalog.pair(Name(b"OutputIntents"), remapper[&oi.0]);
            }

            if let Some(lang) = self.metadata.as_ref().and_then(|m| m.language.as_ref()) {
                catalog.lang(TextStr(lang));
            } else {
                sc.register_validation_error(ValidationError::NoDocumentLanguage);
            }

            if let Some(st) = &self.non_stream.struct_tree_root {
                catalog.pair(Name(b"StructTreeRoot"), remapper[&st.0]);
                let mut mark_info = catalog.mark_info();
                mark_info.marked(true);
                if sc.serialize_settings().pdf_version() >= PdfVersion::Pdf16
                    && sc.serialize_settings().pdf_version() < PdfVersion::Pdf20
                {
                    // We always set suspects to false because it's required by PDF/UA.
                    mark_info.suspects(false);
                }
                mark_info.finish();
            }

            let write_doc_title = sc
                .serialize_settings()
                .validators()
                .requires_display_doc_title();
            let text_direction = self.metadata.as_ref().and_then(|m| m.text_direction);

            if write_doc_title || text_direction.is_some() {
                let mut vp = catalog.viewer_preferences();

                if write_doc_title {
                    vp.display_doc_title(true);
                }

                if let Some(dir) = text_direction {
                    vp.direction(dir.to_pdf());
                }
            }

            let page_layout = self.metadata.as_ref().and_then(|m| m.page_layout);
            if let Some(layout) = page_layout {
                // TwoPageLeft and TwoPageRight are only available PDF 1.5+
                if sc.serialize_settings().pdf_version() >= PdfVersion::Pdf15
                    || !matches!(layout, PageLayout::TwoPageLeft | PageLayout::TwoPageRight)
                {
                    catalog.page_layout(layout.to_pdf());
                }
            }

            if let Some(ol) = &self.non_stream.outline {
                catalog.outlines(remapper[&ol.0]);
            }

            let settings = sc.serialize_settings();
            let validators = settings.validators();
            let write_embedded_files =
                has_embedded_files || validators.requires_embedded_files_when_empty();

            if !named_destinations.is_empty() || write_embedded_files {
                // Cannot use pdf-writer API here because it requires Ref's, while
                // we write our destinations directly into the array.
                let mut names = catalog.names();

                if !named_destinations.is_empty() {
                    let mut dest_name_tree = names.destinations();
                    let mut dest_name_entries = dest_name_tree.names();

                    // "The Names entries in the leaf (or root) nodes shall
                    // contain the tree’s keys and their associated values,
                    // arranged in key-value pairs and shall be sorted lexically
                    // in ascending order by key. Shorter keys shall appear
                    // before longer ones beginning with the same byte sequence.
                    // Any encoding of the keys may be used as long as it is
                    // self-consistent; keys shall be compared for equality on
                    // a simple byte-by-byte basis."
                    let mut sorted = named_destinations.into_iter().collect::<Vec<_>>();
                    // Note that named destinations are guaranteed to be unique,
                    // hence just comparing by the name is enough.
                    sorted.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));

                    for (name, (dest_ref, _)) in sorted {
                        dest_name_entries.insert(Str(name.as_bytes()), remapper[&dest_ref]);
                    }

                    dest_name_entries.finish();
                    dest_name_tree.finish();
                }

                if write_embedded_files {
                    let mut embedded_files_name_tree = names.embedded_files();
                    let mut embedded_name_entries = embedded_files_name_tree.names();

                    for (name, _ref) in &embedded_files {
                        embedded_name_entries.insert(Str(name.as_bytes()), remapper[_ref]);
                    }
                }
            }

            if !embedded_files.is_empty() && settings.supports_associated_files() {
                let mut associated_files = catalog.insert(Name(b"AF")).array().typed();
                for _ref in embedded_files.values() {
                    associated_files.item(remapper[_ref]).finish();
                }
            }

            sc.optional_content
                .write_catalog_entries(&mut catalog, &remapper);

            catalog.finish();
        }

        Ok(pdf)
    }
}

/// Moves the content of `chunk` out and leaves an empty chunk without a buffer.
fn take_chunk(chunk: &mut Chunk) -> Chunk {
    std::mem::replace(chunk, Chunk::with_capacity(0))
}

/// Writes the chunks to `pdf` with the references of `remapper`, and drops each one before it
/// writes the next, so the chunks do not stay in memory next to the finished file.
fn write_chunks<T: Visit>(
    chunks: Vec<T>,
    sc: &mut SerializeContext,
    pdf: &mut Pdf,
    remapper: &HashMap<Ref, Ref>,
) -> KrillaResult<()> {
    for chunk in chunks {
        chunk.visit(sc, &mut |chunk| {
            chunk.renumber_into(pdf, |old| remapper[&old]);
        })?;
    }
    Ok(())
}

/// A part of the PDF, which another thread may still be producing.
enum ChunkSource {
    Chunk(Chunk),
    Page(DChunk),
    Image(Deferred<KrillaResult<Chunk>>),
    EmbeddedPdf(Deferred<KrillaResult<EmbeddedPdfChunk>>),
}

/// The objects extracted from another PDF, with the references of that extraction.
pub(crate) struct EmbeddedPdfChunk {
    /// Empty once `new_chunk` is set.
    original_chunk: Mutex<Chunk>,
    root_ref_mappings: HashMap<Ref, Ref>,
    new_chunk: OnceLock<Chunk>,
}

impl EmbeddedPdfChunk {
    /// `root_ref_mappings` gives the reference in the document for each object of `chunk` that
    /// already has one.
    #[cfg(any(test, feature = "pdf"))]
    pub(crate) fn new(chunk: Chunk, root_ref_mappings: HashMap<Ref, Ref>) -> Self {
        Self {
            original_chunk: Mutex::new(chunk),
            root_ref_mappings,
            new_chunk: OnceLock::new(),
        }
    }
}

/// Visits all chunks in a type.
trait Visit {
    fn visit(&self, sc: &mut SerializeContext, f: &mut impl FnMut(&Chunk)) -> KrillaResult<()>;
}

impl Visit for EmbeddedPdfChunk {
    fn visit(&self, sc: &mut SerializeContext, f: &mut impl FnMut(&Chunk)) -> KrillaResult<()> {
        // Now, we have a chunk that contains everything we need to fully embed the PDF, including
        // the pages we wanted to extract into, as well as all their dependencies. The
        // problem is: during the document creation, we already assigned references to the
        // pages (stored in `SerializerContex::page_infos`), but `hayro_write` created new references
        // for those (stored in `result.root_refs`).

        // Because of this, embedded PDF chunks will be renumbered twice: First, we preprocess the
        // chunk such that page/XObjects are reassigned their original references from the serialize
        // context, and all other objects are assigned new, unique references provided by the
        // serialize context. Then, we renumber them once again by treating them like any other chunk.

        // Since we are calling `visit` twice, we also cache the renumbered chunk. The original is
        // not needed after that, so it is freed here.

        let renumbered = self.new_chunk.get_or_init(|| {
            let mut remapper = self.root_ref_mappings.clone();
            let original = take_chunk(
                &mut self
                    .original_chunk
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
            );

            original.renumber(|old| *remapper.entry(old).or_insert_with(|| sc.new_ref()))
        });

        renumbered.visit(sc, f)
    }
}

impl Visit for ChunkSource {
    fn visit(&self, sc: &mut SerializeContext, f: &mut impl FnMut(&Chunk)) -> KrillaResult<()> {
        match self {
            Self::Chunk(chunk) => chunk.visit(sc, f),
            Self::Page(chunk) => chunk.visit(sc, f),
            Self::Image(chunk) => chunk.visit(sc, f),
            Self::EmbeddedPdf(chunk) => chunk.visit(sc, f),
        }
    }
}

impl Visit for Chunk {
    fn visit(&self, _: &mut SerializeContext, f: &mut impl FnMut(&Chunk)) -> KrillaResult<()> {
        f(self);
        Ok(())
    }
}

impl<T: Visit + Send + Sync + 'static> Visit for Deferred<T> {
    fn visit(&self, sc: &mut SerializeContext, f: &mut impl FnMut(&Chunk)) -> KrillaResult<()> {
        self.wait().visit(sc, f)
    }
}

impl<T: Visit> Visit for KrillaResult<T> {
    fn visit(&self, sc: &mut SerializeContext, f: &mut impl FnMut(&Chunk)) -> KrillaResult<()> {
        self.as_ref().map_err(|e| e.clone())?.visit(sc, f)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::SerializeSettings;

    /// A chunk that counts itself out of `alive` when it is dropped.
    struct Counted {
        chunk: Chunk,
        alive: Rc<Cell<usize>>,
        alive_at_visit: Rc<Cell<Vec<usize>>>,
    }

    impl Visit for Counted {
        fn visit(&self, sc: &mut SerializeContext, f: &mut impl FnMut(&Chunk)) -> KrillaResult<()> {
            let mut seen = self.alive_at_visit.take();
            seen.push(self.alive.get());
            self.alive_at_visit.set(seen);
            self.chunk.visit(sc, f)
        }
    }

    impl Drop for Counted {
        fn drop(&mut self) {
            self.alive.set(self.alive.get() - 1);
        }
    }

    fn chunk_with(object: Ref, target: Ref) -> Chunk {
        let mut chunk = Chunk::new();
        chunk.indirect(object).primitive(target);
        chunk
    }

    #[test]
    fn each_chunk_is_freed_before_the_next_one_is_written() {
        let mut sc = SerializeContext::new(SerializeSettings::default());
        let refs = [sc.new_ref(), sc.new_ref(), sc.new_ref()];
        let alive = Rc::new(Cell::new(refs.len()));
        let alive_at_visit = Rc::new(Cell::new(vec![]));
        let chunks = refs
            .iter()
            .map(|&object| Counted {
                chunk: chunk_with(object, refs[0]),
                alive: alive.clone(),
                alive_at_visit: alive_at_visit.clone(),
            })
            .collect::<Vec<_>>();
        let remapper = refs
            .iter()
            .enumerate()
            .map(|(i, &old)| (old, Ref::new(i as i32 + 1)))
            .collect::<HashMap<_, _>>();

        let mut pdf = Pdf::new();
        write_chunks(chunks, &mut sc, &mut pdf, &remapper).unwrap();

        assert_eq!(alive_at_visit.take(), [3, 2, 1]);
        assert_eq!(
            pdf.refs().collect::<Vec<_>>(),
            refs.map(|old| remapper[&old])
        );
    }

    #[test]
    fn an_embedded_pdf_keeps_only_its_renumbered_chunk() {
        let mut sc = SerializeContext::new(SerializeSettings::default());
        let page_ref = sc.new_ref();
        let (old_page, old_font) = (Ref::new(500), Ref::new(501));
        let mut original = chunk_with(old_page, old_font);
        original.indirect(old_font).primitive(true);
        let embedded = EmbeddedPdfChunk::new(original, HashMap::from([(old_page, page_ref)]));

        let mut visits = vec![];
        for _ in 0..2 {
            embedded
                .visit(&mut sc, &mut |chunk| {
                    visits.push((chunk.refs().collect::<Vec<_>>(), chunk.as_bytes().to_vec()));
                })
                .unwrap();
            assert_eq!(embedded.original_chunk.lock().unwrap().len(), 0);
        }

        let [(first_refs, first_bytes), (second_refs, second_bytes)] = &visits[..] else {
            panic!("each visit gives one chunk");
        };
        assert_eq!(first_refs.len(), 2);
        assert_eq!(first_refs[0], page_ref);
        assert_eq!(
            (first_refs, first_bytes),
            (second_refs, second_bytes),
            "the second visit gives the same chunk as the first"
        );
    }

    #[test]
    fn chunks_are_taken_in_file_order_and_the_root_references_stay() {
        let mut sc = SerializeContext::new(SerializeSettings::default());
        let (tree_ref, page_ref, font_ref) = (sc.new_ref(), sc.new_ref(), sc.new_ref());
        let (pdf_ref, content_ref, form_ref) = (sc.new_ref(), sc.new_ref(), sc.new_ref());
        let image_refs = [sc.new_ref(), sc.new_ref()];
        let mut container = ChunkContainer::new(&sc);
        for image_ref in image_refs {
            let image = Deferred::new(move || Ok(chunk_with(image_ref, image_ref)));
            container.streams.images.push(image);
        }
        container.streams.x_objects = vec![chunk_with(form_ref, form_ref)];
        container.streams.pages = vec![Deferred::new(move || chunk_with(content_ref, content_ref))];
        container.streams.fonts = vec![chunk_with(font_ref, font_ref)];
        container.mixed.embedded_pdfs = vec![Deferred::new(move || {
            let mappings = HashMap::from([(pdf_ref, pdf_ref)]);
            Ok(EmbeddedPdfChunk::new(
                chunk_with(pdf_ref, pdf_ref),
                mappings,
            ))
        })];
        container.non_stream.pages = chunk_with(page_ref, tree_ref);
        container.non_stream.page_tree = Some((tree_ref, chunk_with(tree_ref, page_ref)));

        let mut order = vec![];
        for source in container.take_sources() {
            source
                .visit(&mut sc, &mut |chunk| order.extend(chunk.refs()))
                .unwrap();
        }

        let [first_image, second_image] = image_refs;
        assert_eq!(
            order,
            [
                tree_ref,
                page_ref,
                pdf_ref,
                font_ref,
                content_ref,
                form_ref,
                first_image,
                second_image
            ]
        );
        let (kept_ref, left) = container.non_stream.page_tree.as_ref().unwrap();
        assert_eq!((*kept_ref, left.len()), (tree_ref, 0));
        assert!(container.streams.fonts.is_empty());
    }
}

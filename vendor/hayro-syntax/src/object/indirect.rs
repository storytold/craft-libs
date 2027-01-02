use crate::object::{ObjectIdentifier, ObjectLike};
use crate::reader::Reader;
use crate::reader::{Readable, ReaderContext, ReaderExt, Skippable};

#[derive(Debug, Clone)]
pub(crate) struct IndirectObject<T> {
    id: ObjectIdentifier,
    inner: T,
}

impl<T> IndirectObject<T> {
    pub(crate) fn get(self) -> T {
        self.inner
    }

    pub(crate) fn id(&self) -> &ObjectIdentifier {
        &self.id
    }
}

/// Craft patch (shared resources): whether an indirect object counts as a parent of what is read
/// through it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chain {
    /// The object is refused inside itself, and it is a parent of what its entries name.
    Recorded,
    /// The object is read wherever it is named, and it is not a parent of what its entries name.
    /// This is for resource dictionaries, which a page and the forms, patterns and fonts it draws
    /// can share. Streams and fonts that the dictionary names are still recorded.
    Unrecorded,
}

impl Chain {
    /// Make `ctx` the context of the object `id`. `None` if the object is one of its own parents.
    pub(crate) fn enter(self, ctx: &mut ReaderContext<'_>, id: ObjectIdentifier) -> Option<()> {
        if self == Self::Recorded {
            if ctx.parent_chain_contains(&id) {
                warn!("cycle detected in indirect object: {id:?}");

                return None;
            }
            ctx.parent_chain_push(id);
        }
        ctx.set_obj_number(id);

        Some(())
    }
}

impl<'a, T> IndirectObject<T>
where
    T: ObjectLike<'a>,
{
    fn read_in(r: &mut Reader<'a>, ctx: &ReaderContext<'a>, chain: Chain) -> Option<Self> {
        let mut ctx = ctx.clone();
        let id = r.read_without_context::<ObjectIdentifier>()?;
        chain.enter(&mut ctx, id)?;
        r.skip_white_spaces_and_comments();
        let inner = r.read_with_context::<T>(&ctx)?;
        r.skip_white_spaces_and_comments();
        // We are lenient and don't require it.
        r.forward_tag(b"endobj");

        Some(Self { id, inner })
    }
}

impl<'a, T> Readable<'a> for IndirectObject<T>
where
    T: ObjectLike<'a>,
{
    fn read(r: &mut Reader<'a>, ctx: &ReaderContext<'a>) -> Option<Self> {
        Self::read_in(r, ctx, Chain::Recorded)
    }
}

/// Craft patch (shared resources): an indirect object that is read as [`Chain::Unrecorded`].
pub(crate) struct UnrecordedObject<T>(pub(crate) IndirectObject<T>);

impl<'a, T> Readable<'a> for UnrecordedObject<T>
where
    T: ObjectLike<'a>,
{
    fn read(r: &mut Reader<'a>, ctx: &ReaderContext<'a>) -> Option<Self> {
        IndirectObject::read_in(r, ctx, Chain::Unrecorded).map(Self)
    }
}

impl<T> Skippable for IndirectObject<T>
where
    T: Skippable,
{
    fn skip(r: &mut Reader<'_>, _: bool) -> Option<()> {
        r.skip::<ObjectIdentifier>(false)?;
        r.skip_white_spaces_and_comments();
        r.skip::<T>(false)?;
        r.skip_white_spaces_and_comments();
        // We are lenient and don't require it.
        r.forward_tag(b"endobj");

        Some(())
    }
}

//! The craft libraries in one dependency. Turn on one feature per crate and `ui` for their
//! egui side; import through `craft::<crate>`.
#![warn(missing_docs)]

pub mod egui_fork;

#[cfg(all(feature = "ui-system_fonts", target_arch = "wasm32"))]
compile_error!("`ui-system_fonts` is desktop-only: the system font index needs fontique, which has no web build");
#[cfg(feature = "aaf")]
pub use craft_aaf as aaf;
#[cfg(feature = "aep")]
pub use craft_aep as aep;
#[cfg(feature = "affinity")]
pub use craft_affinity as affinity;
#[cfg(feature = "agent")]
pub use craft_agent as agent;
#[cfg(feature = "ai")]
pub use craft_ai as ai;
#[cfg(feature = "ai-core")]
pub use craft_ai_core as ai_core;
#[cfg(feature = "android-res")]
pub use craft_android_res as android_res;
#[cfg(feature = "anicraft-format")]
pub use craft_anicraft_format as anicraft_format;
#[cfg(feature = "artcraft-account")]
pub use craft_artcraft_account as artcraft_account;
#[cfg(feature = "artcraft-ui")]
pub use craft_artcraft_ui as artcraft_ui;
#[cfg(feature = "asr")]
pub use craft_asr as asr;
#[cfg(feature = "assuan")]
pub use craft_assuan as assuan;
#[cfg(feature = "atomic")]
pub use craft_atomic as atomic;
#[cfg(feature = "audio")]
pub use craft_audio as audio;
#[cfg(feature = "audio-dsp")]
pub use craft_audio_dsp as audio_dsp;
#[cfg(feature = "automation")]
pub use craft_automation as automation;
#[cfg(feature = "avid-media-composer")]
pub use craft_avid_media_composer as avid_media_composer;
#[cfg(feature = "barcode")]
pub use craft_barcode as barcode;
pub use craft_behavior as behavior;
#[cfg(feature = "ber")]
pub use craft_ber as ber;
#[cfg(feature = "browse")]
pub use craft_browse as browse;
#[cfg(feature = "captions")]
pub use craft_captions as captions;
#[cfg(feature = "cdr")]
pub use craft_cdr as cdr;
#[cfg(feature = "cfb")]
pub use craft_cfb as cfb;
#[cfg(feature = "cloud")]
pub use craft_cloud as cloud;
#[cfg(feature = "cloud-google-drive")]
pub use craft_cloud_google_drive as cloud_google_drive;
#[cfg(feature = "cloud-local")]
pub use craft_cloud_local as cloud_local;
#[cfg(feature = "cloud-ui")]
pub use craft_cloud_ui as cloud_ui;
#[cfg(feature = "cms")]
pub use craft_cms as cms;
#[cfg(feature = "codepage")]
pub use craft_codepage as codepage;
#[cfg(feature = "color")]
pub use craft_color as color;
#[cfg(feature = "color-transform")]
pub use craft_color_transform as color_transform;
#[cfg(feature = "color-ui")]
pub use craft_color_ui as color_ui;
#[cfg(feature = "control")]
pub use craft_control as control;
#[cfg(feature = "control-protocol")]
pub use craft_control_protocol as control_protocol;
#[cfg(feature = "cpio")]
pub use craft_cpio as cpio;
#[cfg(feature = "crop-geom")]
pub use craft_crop_geom as crop_geom;
#[cfg(feature = "crs")]
pub use craft_crs as crs;
#[cfg(feature = "crw")]
pub use craft_crw as crw;
#[cfg(feature = "csv")]
pub use craft_csv as csv;
#[cfg(feature = "cutout")]
pub use craft_cutout as cutout;
#[cfg(feature = "dav")]
pub use craft_dav as dav;
#[cfg(feature = "dds")]
pub use craft_dds as dds;
#[cfg(feature = "deckcraft-format")]
pub use craft_deckcraft_format as deckcraft_format;
#[cfg(feature = "designcraft-format")]
pub use craft_designcraft_format as designcraft_format;
#[cfg(feature = "develop")]
pub use craft_develop as develop;
#[cfg(feature = "develop-model")]
pub use craft_develop_model as develop_model;
#[cfg(feature = "dex")]
pub use craft_dex as dex;
#[cfg(feature = "dialogs")]
pub use craft_dialogs as dialogs;
#[cfg(feature = "doc")]
pub use craft_doc as doc;
#[cfg(feature = "doc-binary")]
pub use craft_doc_binary as doc_binary;
#[cfg(feature = "docpath")]
pub use craft_docpath as docpath;
#[cfg(feature = "document-bundle")]
pub use craft_document_bundle as document_bundle;
#[cfg(feature = "docx")]
pub use craft_docx as docx;
#[cfg(feature = "dpx")]
pub use craft_dpx as dpx;
#[cfg(feature = "draw")]
pub use craft_draw as draw;
#[cfg(feature = "drawingml")]
pub use craft_drawingml as drawingml;
#[cfg(feature = "dwg")]
pub use craft_dwg as dwg;
#[cfg(feature = "dxf")]
pub use craft_dxf as dxf;
#[cfg(feature = "ease")]
pub use craft_ease as ease;
#[cfg(feature = "ecproj-format")]
pub use craft_ecproj_format as ecproj_format;
#[cfg(feature = "elf")]
pub use craft_elf as elf;
#[cfg(feature = "embroidery")]
pub use craft_embroidery as embroidery;
#[cfg(feature = "eps")]
pub use craft_eps as eps;
#[cfg(feature = "epub")]
pub use craft_epub as epub;
#[cfg(feature = "esign")]
pub use craft_esign as esign;
#[cfg(feature = "evm")]
pub use craft_evm as evm;
#[cfg(feature = "ews")]
pub use craft_ews as ews;
#[cfg(feature = "exr")]
pub use craft_exr as exr;
#[cfg(feature = "fcproj-format")]
pub use craft_fcproj_format as fcproj_format;
#[cfg(feature = "fig")]
pub use craft_fig as fig;
#[cfg(feature = "figcraft-format")]
pub use craft_figcraft_format as figcraft_format;
#[cfg(feature = "figma-rest")]
pub use craft_figma_rest as figma_rest;
#[cfg(feature = "file-formats")]
pub use craft_file_formats as file_formats;
#[cfg(feature = "file-import")]
pub use craft_file_import as file_import;
#[cfg(feature = "fill-blend")]
pub use craft_fill_blend as fill_blend;
#[cfg(feature = "flags")]
pub use craft_flags as flags;
#[cfg(feature = "flow")]
pub use craft_flow as flow;
#[cfg(feature = "font-catalog")]
pub use craft_font_catalog as font_catalog;
#[cfg(feature = "font-cff2")]
pub use craft_font_cff2 as font_cff2;
#[cfg(feature = "font-cmap")]
pub use craft_font_cmap as font_cmap;
#[cfg(feature = "font-color")]
pub use craft_font_color as font_color;
#[cfg(feature = "font-features")]
pub use craft_font_features as font_features;
#[cfg(feature = "font-info")]
pub use craft_font_info as font_info;
#[cfg(feature = "font-instructions")]
pub use craft_font_instructions as font_instructions;
#[cfg(feature = "font-manager")]
pub use craft_font_manager as font_manager;
#[cfg(feature = "font-marks")]
pub use craft_font_marks as font_marks;
#[cfg(feature = "font-metrics")]
pub use craft_font_metrics as font_metrics;
#[cfg(feature = "font-os-fontconfig")]
pub use craft_font_os_fontconfig as font_os_fontconfig;
#[cfg(feature = "font-os-windows")]
pub use craft_font_os_windows as font_os_windows;
#[cfg(feature = "font-source")]
pub use craft_font_source as font_source;
#[cfg(feature = "font-store")]
pub use craft_font_store as font_store;
#[cfg(feature = "font-subset")]
pub use craft_font_subset as font_subset;
#[cfg(feature = "format")]
pub use craft_format as format;
#[cfg(feature = "frame")]
pub use craft_frame as frame;
#[cfg(feature = "gainmap")]
pub use craft_gainmap as gainmap;
#[cfg(feature = "gcode")]
pub use craft_gcode as gcode;
#[cfg(feature = "geom")]
pub use craft_geom as geom;
#[cfg(feature = "gif")]
pub use craft_gif as gif;
#[cfg(feature = "gpu")]
pub use craft_gpu as gpu;
#[cfg(feature = "gpu-device")]
pub use craft_gpu_device as gpu_device;
#[cfg(feature = "gpu-null")]
pub use craft_gpu_null as gpu_null;
#[cfg(feature = "gpu-providers")]
pub use craft_gpu_providers as gpu_providers;
#[cfg(feature = "gpu-wgpu")]
pub use craft_gpu_wgpu as gpu_wgpu;
#[cfg(feature = "gpu-yuv")]
pub use craft_gpu_yuv as gpu_yuv;
#[cfg(feature = "gridcraft-format")]
pub use craft_gridcraft_format as gridcraft_format;
#[cfg(feature = "guard")]
pub use craft_guard as guard;
#[cfg(feature = "gzip")]
pub use craft_gzip as gzip;
#[cfg(feature = "haptics")]
pub use craft_haptics as haptics;
#[cfg(feature = "har")]
pub use craft_har as har;
#[cfg(feature = "hdr")]
pub use craft_hdr as hdr;
#[cfg(feature = "heif")]
pub use craft_heif as heif;
pub use craft_host as host;
#[cfg(feature = "html")]
pub use craft_html as html;
#[cfg(feature = "http-log")]
pub use craft_http_log as http_log;
#[cfg(feature = "http-server")]
pub use craft_http_server as http_server;
#[cfg(feature = "http-url")]
pub use craft_http_url as http_url;
pub use craft_i18n as i18n;
#[cfg(feature = "i18n-build")]
pub use craft_i18n_build as i18n_build;
#[cfg(feature = "ical")]
pub use craft_ical as ical;
#[cfg(feature = "idml")]
pub use craft_idml as idml;
#[cfg(feature = "image-codecs")]
pub use craft_image_codecs as image_codecs;
#[cfg(feature = "imaging")]
pub use craft_imaging as imaging;
#[cfg(feature = "indd")]
pub use craft_indd as indd;
#[cfg(feature = "insv")]
pub use craft_insv as insv;
#[cfg(feature = "ipc")]
pub use craft_ipc as ipc;
#[cfg(feature = "ipp")]
pub use craft_ipp as ipp;
#[cfg(feature = "iso9660")]
pub use craft_iso9660 as iso9660;
#[cfg(feature = "java-class")]
pub use craft_java_class as java_class;
#[cfg(feature = "jmap")]
pub use craft_jmap as jmap;
#[cfg(feature = "jpeg")]
pub use craft_jpeg as jpeg;
#[cfg(feature = "jsonc")]
pub use craft_jsonc as jsonc;
#[cfg(feature = "jsonrpc")]
pub use craft_jsonrpc as jsonrpc;
#[cfg(feature = "jxl")]
pub use craft_jxl as jxl;
#[cfg(feature = "keymap")]
pub use craft_keymap as keymap;
#[cfg(feature = "kiwi")]
pub use craft_kiwi as kiwi;
#[cfg(feature = "kra")]
pub use craft_kra as kra;
#[cfg(feature = "latex")]
pub use craft_latex as latex;
#[cfg(feature = "layers")]
pub use craft_layers as layers;
#[cfg(feature = "libvirt-xml")]
pub use craft_libvirt_xml as libvirt_xml;
#[cfg(feature = "lottie")]
pub use craft_lottie as lottie;
#[cfg(feature = "machine")]
pub use craft_machine as machine;
#[cfg(feature = "macho")]
pub use craft_macho as macho;
#[cfg(feature = "markdown")]
pub use craft_markdown as markdown;
#[cfg(feature = "material-document")]
pub use craft_material_document as material_document;
#[cfg(feature = "material-graph")]
pub use craft_material_graph as material_graph;
#[cfg(feature = "material-nodes")]
pub use craft_material_nodes as material_nodes;
#[cfg(feature = "material-source")]
pub use craft_material_source as material_source;
#[cfg(feature = "materialx")]
pub use craft_materialx as materialx;
#[cfg(feature = "math")]
pub use craft_math as math;
#[cfg(feature = "mcmat")]
pub use craft_mcmat as mcmat;
#[cfg(feature = "mcp")]
pub use craft_mcp as mcp;
#[cfg(feature = "mcp-server")]
pub use craft_mcp_server as mcp_server;
#[cfg(feature = "media")]
pub use craft_media as media;
#[cfg(feature = "media-catalog")]
pub use craft_media_catalog as media_catalog;
#[cfg(feature = "media-source")]
pub use craft_media_source as media_source;
#[cfg(feature = "memory")]
pub use craft_memory as memory;
#[cfg(feature = "menu")]
pub use craft_menu as menu;
#[cfg(feature = "mesh")]
pub use craft_mesh as mesh;
#[cfg(feature = "mesh-ops")]
pub use craft_mesh_ops as mesh_ops;
#[cfg(feature = "metadata")]
pub use craft_metadata as metadata;
#[cfg(feature = "metafile")]
pub use craft_metafile as metafile;
#[cfg(feature = "midi")]
pub use craft_midi as midi;
#[cfg(feature = "mime")]
pub use craft_mime as mime;
#[cfg(feature = "model-list")]
pub use craft_model_list as model_list;
#[cfg(feature = "model-store")]
pub use craft_model_store as model_store;
#[cfg(feature = "naming")]
pub use craft_naming as naming;
#[cfg(feature = "native-crash")]
pub use craft_native_crash as native_crash;
#[cfg(feature = "nest")]
pub use craft_nest as nest;
#[cfg(feature = "nightly")]
pub use craft_nightly as nightly;
#[cfg(feature = "objects")]
pub use craft_objects as objects;
#[cfg(feature = "odf")]
pub use craft_odf as odf;
#[cfg(feature = "ods")]
pub use craft_ods as ods;
#[cfg(feature = "offcrypto")]
pub use craft_offcrypto as offcrypto;
#[cfg(feature = "opc")]
pub use craft_opc as opc;
#[cfg(feature = "openpgp")]
pub use craft_openpgp as openpgp;
#[cfg(feature = "ora")]
pub use craft_ora as ora;
#[cfg(feature = "osinfo")]
pub use craft_osinfo as osinfo;
#[cfg(feature = "ovf")]
pub use craft_ovf as ovf;
#[cfg(feature = "pages")]
pub use craft_pages as pages;
#[cfg(feature = "palette")]
pub use craft_palette as palette;
#[cfg(feature = "pathops")]
pub use craft_pathops as pathops;
#[cfg(feature = "pbr")]
pub use craft_pbr as pbr;
#[cfg(feature = "pcap")]
pub use craft_pcap as pcap;
#[cfg(feature = "pcraft-bundle")]
pub use craft_pcraft_bundle as pcraft_bundle;
#[cfg(feature = "pcraft-format")]
pub use craft_pcraft_format as pcraft_format;
#[cfg(feature = "pdf")]
pub use craft_pdf as pdf;
#[cfg(feature = "pdn")]
pub use craft_pdn as pdn;
#[cfg(feature = "pe")]
pub use craft_pe as pe;
#[cfg(feature = "penpot")]
pub use craft_penpot as penpot;
#[cfg(feature = "pkcs7")]
pub use craft_pkcs7 as pkcs7;
#[cfg(feature = "platform")]
pub use craft_platform as platform;
#[cfg(feature = "plist")]
pub use craft_plist as plist;
#[cfg(feature = "plotter")]
pub use craft_plotter as plotter;
#[cfg(feature = "plugin-ui")]
pub use craft_plugin_ui as plugin_ui;
#[cfg(feature = "png")]
pub use craft_png as png;
#[cfg(feature = "ppt-binary")]
pub use craft_ppt_binary as ppt_binary;
#[cfg(feature = "pptx")]
pub use craft_pptx as pptx;
#[cfg(feature = "prc")]
pub use craft_prc as prc;
#[cfg(feature = "prepress")]
pub use craft_prepress as prepress;
#[cfg(feature = "press-print")]
pub use craft_press_print as press_print;
#[cfg(feature = "preview-policy")]
pub use craft_preview_policy as preview_policy;
#[cfg(feature = "print")]
pub use craft_print as print;
#[cfg(feature = "problem-report")]
pub use craft_problem_report as problem_report;
#[cfg(feature = "proof")]
pub use craft_proof as proof;
#[cfg(feature = "proto")]
pub use craft_proto as proto;
#[cfg(feature = "prproj")]
pub use craft_prproj as prproj;
#[cfg(feature = "ps")]
pub use craft_ps as ps;
#[cfg(feature = "psd")]
pub use craft_psd as psd;
#[cfg(feature = "pst")]
pub use craft_pst as pst;
#[cfg(feature = "publish")]
pub use craft_publish as publish;
#[cfg(feature = "qcow2")]
pub use craft_qcow2 as qcow2;
#[cfg(feature = "qmp")]
pub use craft_qmp as qmp;
#[cfg(feature = "quit")]
pub use craft_quit as quit;
#[cfg(feature = "raster-codecs")]
pub use craft_raster_codecs as raster_codecs;
#[cfg(feature = "raster3d")]
pub use craft_raster3d as raster3d;
#[cfg(feature = "raw")]
pub use craft_raw as raw;
#[cfg(feature = "review")]
pub use craft_review as review;
#[cfg(feature = "rfb")]
pub use craft_rfb as rfb;
#[cfg(feature = "rtf")]
pub use craft_rtf as rtf;
#[cfg(feature = "runner")]
pub use craft_runner as runner;
#[cfg(feature = "sbs")]
pub use craft_sbs as sbs;
#[cfg(feature = "scanner")]
pub use craft_scanner as scanner;
#[cfg(feature = "scopes")]
pub use craft_scopes as scopes;
#[cfg(feature = "score")]
pub use craft_score as score;
#[cfg(feature = "scraft-format")]
pub use craft_scraft_format as scraft_format;
#[cfg(feature = "settings")]
pub use craft_settings as settings;
#[cfg(feature = "sf2")]
pub use craft_sf2 as sf2;
#[cfg(feature = "shared-vec")]
pub use craft_shared_vec as shared_vec;
#[cfg(feature = "sheet")]
pub use craft_sheet as sheet;
#[cfg(feature = "shx")]
pub use craft_shx as shx;
#[cfg(feature = "silhouette-studio")]
pub use craft_silhouette_studio as silhouette_studio;
#[cfg(feature = "sketch")]
pub use craft_sketch as sketch;
#[cfg(feature = "smime")]
pub use craft_smime as smime;
#[cfg(feature = "snappy")]
pub use craft_snappy as snappy;
#[cfg(feature = "sniff")]
pub use craft_sniff as sniff;
#[cfg(feature = "sourcemap")]
pub use craft_sourcemap as sourcemap;
#[cfg(feature = "sqlite")]
pub use craft_sqlite as sqlite;
#[cfg(feature = "ssip")]
pub use craft_ssip as ssip;
#[cfg(feature = "stencilcraft-document")]
pub use craft_stencilcraft_document as stencilcraft_document;
#[cfg(feature = "stencilcraft-format")]
pub use craft_stencilcraft_format as stencilcraft_format;
#[cfg(feature = "stream-codecs")]
pub use craft_stream_codecs as stream_codecs;
#[cfg(feature = "suite-account")]
pub use craft_suite_account as suite_account;
#[cfg(feature = "svg")]
pub use craft_svg as svg;
#[cfg(feature = "table")]
pub use craft_table as table;
#[cfg(feature = "tablet")]
pub use craft_tablet as tablet;
#[cfg(feature = "tar")]
pub use craft_tar as tar;
#[cfg(feature = "tcraft")]
pub use craft_tcraft as tcraft;
#[cfg(feature = "text")]
pub use craft_text as text;
#[cfg(feature = "texture")]
pub use craft_texture as texture;
#[cfg(feature = "tga")]
pub use craft_tga as tga;
pub use craft_theme as theme;
#[cfg(feature = "theme-automation")]
pub use craft_theme_automation as theme_automation;
#[cfg(feature = "theme-editor")]
pub use craft_theme_editor as theme_editor;
#[cfg(feature = "theme-store")]
pub use craft_theme_store as theme_store;
#[cfg(feature = "tiff")]
pub use craft_tiff as tiff;
#[cfg(feature = "time")]
pub use craft_time as time;
#[cfg(feature = "timeline")]
pub use craft_timeline as timeline;
#[cfg(feature = "trace")]
pub use craft_trace as trace;
#[cfg(feature = "tracked")]
pub use craft_tracked as tracked;
#[cfg(feature = "ui")]
pub use craft_ui as ui;
#[cfg(feature = "update")]
pub use craft_update as update;
#[cfg(feature = "usd")]
pub use craft_usd as usd;
#[cfg(feature = "vbox")]
pub use craft_vbox as vbox;
#[cfg(feature = "vcard")]
pub use craft_vcard as vcard;
#[cfg(feature = "vdi")]
pub use craft_vdi as vdi;
#[cfg(feature = "vectorcraft-format")]
pub use craft_vectorcraft_format as vectorcraft_format;
#[cfg(feature = "vectordrawable")]
pub use craft_vectordrawable as vectordrawable;
#[cfg(feature = "vhd")]
pub use craft_vhd as vhd;
#[cfg(feature = "video")]
pub use craft_video as video;
#[cfg(feature = "vmdk")]
pub use craft_vmdk as vmdk;
#[cfg(feature = "vmx")]
pub use craft_vmx as vmx;
#[cfg(feature = "vt100")]
pub use craft_vt100 as vt100;
#[cfg(feature = "wasm")]
pub use craft_wasm as wasm;
#[cfg(feature = "wayland")]
pub use craft_wayland as wayland;
#[cfg(feature = "web-api")]
pub use craft_web_api as web_api;
#[cfg(feature = "web-host")]
pub use craft_web_host as web_host;
#[cfg(feature = "webp")]
pub use craft_webp as webp;
#[cfg(feature = "window")]
pub use craft_window as window;
#[cfg(feature = "wordmodel")]
pub use craft_wordmodel as wordmodel;
#[cfg(feature = "xcf")]
pub use craft_xcf as xcf;
#[cfg(feature = "xfa")]
pub use craft_xfa as xfa;
#[cfg(feature = "xfdf")]
pub use craft_xfdf as xfdf;
#[cfg(feature = "xfl")]
pub use craft_xfl as xfl;
#[cfg(feature = "xls")]
pub use craft_xls as xls;
#[cfg(feature = "xlsx")]
pub use craft_xlsx as xlsx;
#[cfg(feature = "xml")]
pub use craft_xml as xml;
#[cfg(feature = "y4m")]
pub use craft_y4m as y4m;
#[cfg(feature = "zip")]
pub use craft_zip as zip;
#[cfg(feature = "ui")]
pub use egui;

/// The types an app imports first: the host handle, a dialog stack, the dialog outcome and the theme
/// tokens.
pub mod prelude {
    pub use craft_host::{AppInfo, Host, Section};
    pub use craft_theme::Tokens;
    #[cfg(feature = "ui")]
    pub use craft_ui::{contract::Outcome, dialog::DialogStack};
}

#[cfg(test)]
extern crate self as craft;

#[cfg(test)]
#[path = "../tests/main.rs"]
mod integration;

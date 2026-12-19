pub mod cell;
pub mod page;
pub mod parser;
pub mod protocols;
pub mod search;
pub mod terminal;
mod zlib;

pub use cell::{
    Cell, Color, GraphemePool, HyperlinkEntry, HyperlinkPool, Style, StyleFlags, StyleTable,
    UnderlineStyle,
};
pub use page::{PageMemoryStats, PageRing, RowMeta, SemanticZone};
pub use protocols::{
    DEFAULT_KITTY_IMAGE_STORAGE_LIMIT, KeyEventKind, KeyMods, KittyGraphicsStore, KittyImage,
    KittyImageFormat, KittyKeyboardFlags, KittyPlacement, MouseButtonKind, PromptBlock,
    PromptBlockIndex, TermKey, encode_key_event, encode_key_event_full, encode_mouse_event,
};
pub use search::{SearchEngine, SearchMatch};
pub use terminal::{
    Cursor, CursorStyle, GraphemeWidthMethod, MouseTrackingMode, ProgressReport, Selection,
    Terminal, TerminalModes,
};

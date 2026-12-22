//! The integration binary of craft-ui-bench. It installs the counting allocator, so its tests can measure what the
//! library allocates.

use craft_ui_bench::CountingAlloc;

#[global_allocator]
static ALLOCATOR: CountingAlloc = CountingAlloc;

mod default_fonts;

use std::process::ExitCode;

// mimalloc handles a server's many small, short-lived allocations across threads faster than the system allocator...
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

// Some request futures outgrow the 2 MiB default worker stack (notably in debug builds). Runtime threads
// read this before the first one spawns, and only the pages actually touched are committed.
const MIN_THREAD_STACK_BYTES: &str = "33554432";

fn main() -> ExitCode {
    if std::env::var_os("RUST_MIN_STACK").is_none() {
        // SAFETY: no other thread exists yet.
        unsafe { std::env::set_var("RUST_MIN_STACK", MIN_THREAD_STACK_BYTES) };
    }

    app::configure().run()
}

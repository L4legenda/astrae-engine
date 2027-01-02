#[cfg(not(target_arch = "wasm32"))]
mod export;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> anyhow::Result<()> {
    export::run()
}

#[cfg(target_arch = "wasm32")]
mod scene;

#[cfg(target_arch = "wasm32")]
fn main() {}

use std::path::{Path, PathBuf};

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let target = manifest.join("../src/lib/ipc/bindings.ts");
    let check = std::env::args().any(|argument| argument == "--check");
    if !check {
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        return tools_desktop_lib::export_bindings(&target);
    }

    let temporary = temporary_binding_path(&manifest);
    tools_desktop_lib::export_bindings(&temporary)?;
    let generated = std::fs::read(&temporary).map_err(|error| error.to_string())?;
    let _ = std::fs::remove_file(&temporary);
    let existing = std::fs::read(&target).map_err(|_| {
        "缺少生成的 TypeScript bindings，请先运行 pnpm bindings:generate".to_string()
    })?;
    if generated != existing {
        return Err("TypeScript bindings 已过期，请运行 pnpm bindings:generate".to_string());
    }
    Ok(())
}

fn temporary_binding_path(manifest: &Path) -> PathBuf {
    manifest.join("target/bindings.check.ts")
}

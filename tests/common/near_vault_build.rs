//! Build the real `sudostake/near_vault` WASM for sandbox tests.
//!
//! Resolution order:
//! 1. `NEAR_VAULT_DIR` or `NEAR_VAULT_PATH` pointing at an existing checkout
//! 2. Otherwise clone/update `https://github.com/sudostake/near_vault` (`main`)
//!    into `target/near_vault_cache/near_vault`
//!
//! The WASM is compiled once per test process with `OnceLock`.

use std::env;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

const NEAR_VAULT_GIT_URL: &str = "https://github.com/sudostake/near_vault.git";
const NEAR_VAULT_GIT_BRANCH: &str = "main";
const WASM_RELATIVE_PATH: &str = "wasm32-unknown-unknown/release/near_vault.wasm";
const BUILD_LOCK_TIMEOUT: Duration = Duration::from_secs(600);

static REAL_NEAR_VAULT_WASM: OnceLock<Vec<u8>> = OnceLock::new();

/// Returns the compiled real `near_vault` WASM, building it on first use.
pub fn real_near_vault_wasm() -> &'static [u8] {
    REAL_NEAR_VAULT_WASM.get_or_init(|| {
        build_real_near_vault_wasm().unwrap_or_else(|err| {
            panic!("failed to build real near_vault WASM: {err}");
        })
    })
}

fn build_real_near_vault_wasm() -> Result<Vec<u8>, String> {
    let factory_root = factory_root()?;
    let cache_root = factory_root.join("target").join("near_vault_cache");
    fs::create_dir_all(&cache_root).map_err(|err| {
        format!(
            "failed to create near_vault cache directory {}: {err}",
            cache_root.display()
        )
    })?;

    let _lock = BuildLock::acquire(cache_root.join("build.lock"))?;
    let vault_dir = resolve_near_vault_dir(&cache_root)?;
    compile_near_vault_wasm(&vault_dir)
}

fn factory_root() -> Result<PathBuf, String> {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").map_err(|_| {
        "CARGO_MANIFEST_DIR is not set; run this helper from cargo test".to_string()
    })?;
    Ok(PathBuf::from(manifest_dir))
}

fn resolve_near_vault_dir(cache_root: &Path) -> Result<PathBuf, String> {
    if let Some(override_dir) = local_near_vault_override()? {
        return Ok(override_dir);
    }

    let clone_dir = cache_root.join("near_vault");
    clone_or_update_near_vault(&clone_dir)?;
    Ok(clone_dir)
}

fn local_near_vault_override() -> Result<Option<PathBuf>, String> {
    for key in ["NEAR_VAULT_DIR", "NEAR_VAULT_PATH"] {
        if let Ok(value) = env::var(key) {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                continue;
            }
            let path = PathBuf::from(trimmed);
            let resolved = if path.is_absolute() {
                path
            } else {
                factory_root()?.join(path)
            };
            validate_near_vault_checkout(&resolved).map_err(|err| {
                format!(
                    "{key}={} is not a usable near_vault checkout: {err}",
                    resolved.display()
                )
            })?;
            return Ok(Some(resolved));
        }
    }
    Ok(None)
}

fn validate_near_vault_checkout(path: &Path) -> Result<(), String> {
    if !path.is_dir() {
        return Err(format!("{} is not a directory", path.display()));
    }
    let manifest = path.join("Cargo.toml");
    if !manifest.is_file() {
        return Err(format!("{} is missing Cargo.toml", path.display()));
    }
    Ok(())
}

fn clone_or_update_near_vault(clone_dir: &Path) -> Result<(), String> {
    if clone_dir.join(".git").is_dir() {
        update_near_vault_checkout(clone_dir)
    } else {
        if clone_dir.exists() {
            fs::remove_dir_all(clone_dir).map_err(|err| {
                format!(
                    "failed to remove invalid near_vault cache at {}: {err}",
                    clone_dir.display()
                )
            })?;
        }
        clone_near_vault(clone_dir)
    }
}

fn clone_near_vault(clone_dir: &Path) -> Result<(), String> {
    if let Some(parent) = clone_dir.parent() {
        fs::create_dir_all(parent).map_err(|err| {
            format!(
                "failed to create near_vault clone parent {}: {err}",
                parent.display()
            )
        })?;
    }

    run_command(
        Command::new("git").args([
            "clone",
            "--depth",
            "1",
            "--branch",
            NEAR_VAULT_GIT_BRANCH,
            NEAR_VAULT_GIT_URL,
            clone_dir
                .to_str()
                .ok_or_else(|| format!("non-utf8 clone path {}", clone_dir.display()))?,
        ]),
        "git clone sudostake/near_vault",
    )?;
    validate_near_vault_checkout(clone_dir)
}

fn update_near_vault_checkout(clone_dir: &Path) -> Result<(), String> {
    run_command(
        Command::new("git").current_dir(clone_dir).args([
            "fetch",
            "--depth",
            "1",
            "origin",
            NEAR_VAULT_GIT_BRANCH,
        ]),
        "git fetch origin main",
    )?;
    run_command(
        Command::new("git").current_dir(clone_dir).args([
            "checkout",
            "--force",
            NEAR_VAULT_GIT_BRANCH,
        ]),
        "git checkout main",
    )?;
    run_command(
        Command::new("git").current_dir(clone_dir).args([
            "reset",
            "--hard",
            &format!("origin/{NEAR_VAULT_GIT_BRANCH}"),
        ]),
        "git reset --hard origin/main",
    )?;
    validate_near_vault_checkout(clone_dir)
}

fn compile_near_vault_wasm(vault_dir: &Path) -> Result<Vec<u8>, String> {
    ensure_wasm_target(vault_dir)?;

    let target_dir = vault_target_dir(vault_dir);
    fs::create_dir_all(&target_dir).map_err(|err| {
        format!(
            "failed to create near_vault target directory {}: {err}",
            target_dir.display()
        )
    })?;

    let mut command = Command::new("cargo");
    command
        .current_dir(vault_dir)
        .args([
            "build",
            "--locked",
            "--target",
            "wasm32-unknown-unknown",
            "--release",
        ])
        .env("CARGO_TARGET_DIR", &target_dir);
    sanitize_nested_cargo_env(&mut command);
    apply_near_cfg_rustflags(&mut command);

    run_command(&mut command, "cargo build near_vault wasm")?;

    let wasm_path = target_dir.join(WASM_RELATIVE_PATH);
    fs::read(&wasm_path).map_err(|err| {
        format!(
            "near_vault WASM was not produced at {}: {err}",
            wasm_path.display()
        )
    })
}

fn vault_target_dir(vault_dir: &Path) -> PathBuf {
    vault_dir.join("target")
}

fn ensure_wasm_target(vault_dir: &Path) -> Result<(), String> {
    // Honor near_vault's rust-toolchain.toml when present.
    let rustup = Command::new("rustup")
        .current_dir(vault_dir)
        .args(["target", "add", "wasm32-unknown-unknown"])
        .status();
    match rustup {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!(
            "rustup target add wasm32-unknown-unknown failed with {status}"
        )),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!(
            "failed to invoke rustup to install wasm32-unknown-unknown: {err}"
        )),
    }
}

fn sanitize_nested_cargo_env(command: &mut Command) {
    // Parent `cargo test` injects these and they would override near_vault's
    // `.cargo/config.toml` rustflags (`--cfg near`).
    for key in [
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_MAKEFLAGS",
        "CARGO_MANIFEST_DIR",
        "CARGO_MANIFEST_PATH",
        "OUT_DIR",
    ] {
        command.env_remove(key);
    }
}

fn apply_near_cfg_rustflags(command: &mut Command) {
    // If the caller exported RUSTFLAGS, Cargo ignores `.cargo/config.toml`.
    // Keep the exported flags and ensure `--cfg near` is still present.
    if let Ok(existing) = env::var("RUSTFLAGS") {
        if rustflags_include_near_cfg(&existing) {
            command.env("RUSTFLAGS", existing);
        } else if existing.trim().is_empty() {
            command.env("RUSTFLAGS", "--cfg near");
        } else {
            command.env("RUSTFLAGS", format!("{existing} --cfg near"));
        }
    }
}

fn rustflags_include_near_cfg(rustflags: &str) -> bool {
    rustflags.split_whitespace().any(|flag| flag == "near")
        || rustflags.contains("cfg(near)")
        || rustflags.contains("--cfg=near")
}

fn run_command(command: &mut Command, label: &str) -> Result<(), String> {
    let output = command
        .output()
        .map_err(|err| format!("{label} failed to start: {err}"))?;
    if output.status.success() {
        return Ok(());
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(format!(
        "{label} failed with {}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    ))
}

struct BuildLock {
    path: PathBuf,
}

impl BuildLock {
    fn acquire(path: PathBuf) -> Result<Self, String> {
        let started = Instant::now();
        loop {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    let _ = writeln!(file, "{}", std::process::id());
                    return Ok(Self { path });
                }
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                    if !lock_holder_alive(&path) {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    if started.elapsed() > BUILD_LOCK_TIMEOUT {
                        return Err(format!(
                            "timed out waiting for near_vault build lock {}",
                            path.display()
                        ));
                    }
                    thread::sleep(Duration::from_millis(200));
                }
                Err(err) => {
                    return Err(format!(
                        "failed to acquire near_vault build lock {}: {err}",
                        path.display()
                    ));
                }
            }
        }
    }
}

impl Drop for BuildLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn lock_holder_alive(path: &Path) -> bool {
    let Ok(contents) = fs::read_to_string(path) else {
        return true;
    };
    let Ok(pid) = contents.trim().parse::<u32>() else {
        return true;
    };
    Path::new(&format!("/proc/{pid}")).exists()
}

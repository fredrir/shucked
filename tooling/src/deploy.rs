use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

use crate::runner::{
    RunOptions, find_repo_root, print_section, print_step, print_success, print_warning,
    run_command,
};

/// Build release binaries and install them into the local environment.
pub fn run_deploy() -> Result<()> {
    let repo_root = find_repo_root()?;
    print_section("Deploy");
    build_release(&repo_root)?;
    install_binaries(&repo_root)?;
    print_success("Shucked binaries installed.");
    Ok(())
}

fn build_release(repo_root: &Path) -> Result<()> {
    print_step("Building release binaries...");
    let opts = RunOptions {
        cwd: Some(repo_root),
        ..Default::default()
    };
    run_command(
        "cargo",
        &[
            "build",
            "--release",
            "--locked",
            "-p",
            "shucked-cli",
            "-p",
            "shucked-server",
        ],
        &opts,
    )?;
    Ok(())
}

fn install_binaries(repo_root: &Path) -> Result<()> {
    let install_dir = local_bin_dir()?;
    std::fs::create_dir_all(&install_dir)
        .with_context(|| format!("Failed to create {}", install_dir.display()))?;

    let release_dir = repo_root.join("target/release");
    let (cli_bin, server_bin) = binary_names();

    for binary in [cli_bin, server_bin] {
        let src = release_dir.join(binary);
        if !src.is_file() {
            bail!("Failed to find built binary at {}", src.display());
        }

        let dst = install_dir.join(binary);
        // Replacing the file avoids ETXTBSY when the old binary is running
        let _ = std::fs::remove_file(&dst);
        std::fs::copy(&src, &dst)
            .with_context(|| format!("Failed to install {}", dst.display()))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dst, std::fs::Permissions::from_mode(0o755))?;
        }

        print_step(&format!("Installed {}", dst.display()));
    }

    if !is_on_path(&install_dir) {
        print_warning(&format!(
            "{} is not on PATH; add it to use the installed binaries.",
            install_dir.display()
        ));
    }

    Ok(())
}

/// Platform-specific names of the built Shucked binaries.
fn binary_names() -> (&'static str, &'static str) {
    if cfg!(target_os = "windows") {
        ("shucked.exe", "shucked-server.exe")
    } else {
        ("shucked", "shucked-server")
    }
}

fn local_bin_dir() -> Result<PathBuf> {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .context("Could not resolve the home directory")?;
    Ok(PathBuf::from(home).join(".local/bin"))
}

fn is_on_path(dir: &Path) -> bool {
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).any(|entry| entry == dir))
        .unwrap_or(false)
}

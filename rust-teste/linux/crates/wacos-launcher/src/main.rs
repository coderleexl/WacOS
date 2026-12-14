#![forbid(unsafe_code)]

use std::{
    env,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};
use wacos_core::cli::{Framework, LaunchOptions};

fn binary_name(framework: Framework) -> &'static str {
    match framework {
        Framework::Egui => "wacos-linux-preview",
        Framework::Gpui => "wacos-linux-gpui",
    }
}

fn resolve_target_binary(self_exe: &Path, framework: Framework) -> PathBuf {
    let name = binary_name(framework);
    self_exe
        .parent()
        .map(|dir| dir.join(name))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

/// Strip launcher-only flags (`--framework ...`) before forwarding to the egui binary,
/// which keeps strict CLI compatibility with existing test scripts.
fn forward_args(raw: &[String], framework: Framework) -> Vec<String> {
    if framework == Framework::Gpui {
        return raw.to_vec();
    }
    let mut out = Vec::with_capacity(raw.len());
    let mut iter = raw.iter();
    while let Some(arg) = iter.next() {
        if arg == "--framework" {
            let _ = iter.next();
            continue;
        }
        if arg.starts_with("--framework=")
            || arg == "--skia"
            || arg.starts_with("--skia=")
            || arg == "--wgpu"
        {
            continue;
        }
        out.push(arg.clone());
    }
    out
}

fn main() {
    let raw: Vec<String> = env::args().skip(1).collect();
    let opts = match LaunchOptions::parse(&raw) {
        Ok(opts) => opts,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };
    if opts.help {
        println!("{}", LaunchOptions::help_text());
        return;
    }

    let framework = opts.framework.unwrap_or(Framework::Gpui);
    let self_exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("wacos-linux"));
    let target = resolve_target_binary(&self_exe, framework);
    let forwarded = forward_args(&raw, framework);

    let err = Command::new(&target)
        .args(&forwarded)
        .env("WACOS_FRAMEWORK", framework.as_str())
        .exec();
    eprintln!(
        "Failed to launch {} ({}): {err}",
        target.display(),
        framework.as_str()
    );
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_gpui_only_flags_when_forwarding_to_egui() {
        let raw: Vec<String> = [
            "--framework",
            "egui",
            "--skia=vulkan",
            "--scene",
            "controls",
            "--appearance",
            "dark",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert_eq!(
            forward_args(&raw, Framework::Egui),
            vec!["--scene", "controls", "--appearance", "dark"]
        );
        assert_eq!(forward_args(&raw, Framework::Gpui), raw);
    }
}

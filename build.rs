use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;

fn main() {
    // Build number management
    let build_number_file = "build_number.txt";
    let build_number = if Path::new(build_number_file).exists() {
        let content = fs::read_to_string(build_number_file).unwrap_or_else(|_| "0".to_string());
        content.trim().parse::<u32>().unwrap_or(0)
    } else {
        1
    };

    // Prefer CI-provided build numbers when available.
    let env_build_number = env::var("BUILD_NUMBER")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());

    // Don't increment build number in CI - it's managed by workflow.
    let is_ci = env::var("CI").is_ok() || env::var("GITHUB_ACTIONS").is_ok();
    let final_build_number = if let Some(number) = env_build_number {
        number
    } else if is_ci {
        build_number
    } else {
        let incremented = build_number + 1;
        fs::write(build_number_file, incremented.to_string())
            .expect("Failed to write build number");
        incremented
    };

    // Create version information
    let base_version = env::var("CARGO_PKG_VERSION").unwrap();
    let full_version = format!("{}+build.{}", base_version, final_build_number);

    // Set environment variables for use in the binary
    println!("cargo:rustc-env=BASE_VERSION={}", base_version);
    println!("cargo:rustc-env=BUILD_NUMBER={}", final_build_number);
    println!("cargo:rustc-env=FULL_VERSION={}", full_version);

    // Add build timestamp
    let build_time = if let Ok(output) = Command::new("date")
        .args(["+%Y-%m-%d %H:%M:%S UTC"])
        .output()
    {
        String::from_utf8(output.stdout)
            .unwrap_or_default()
            .trim()
            .to_string()
    } else {
        // Fallback for systems without date command
        "Build timestamp unavailable".to_string()
    };
    println!("cargo:rustc-env=BUILD_TIME={}", build_time);

    // Add git commit hash if available
    if let Ok(output) = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
    {
        if output.status.success() {
            let git_hash = String::from_utf8(output.stdout).unwrap().trim().to_string();
            println!("cargo:rustc-env=GIT_HASH={}", git_hash);
        }
    }

    // Add git tag if available
    if let Ok(output) = Command::new("git")
        .args(["describe", "--tags", "--exact-match"])
        .output()
    {
        if output.status.success() {
            let git_tag = String::from_utf8(output.stdout).unwrap().trim().to_string();
            println!("cargo:rustc-env=GIT_TAG={}", git_tag);
        }
    }

    // Add build host information
    if let Ok(hostname) = env::var("HOSTNAME").or_else(|_| env::var("COMPUTERNAME")) {
        println!("cargo:rustc-env=BUILD_HOST={}", hostname);
    }

    // Add Rust version
    if let Ok(output) = Command::new("rustc").args(["--version"]).output() {
        if output.status.success() {
            let rust_version = String::from_utf8(output.stdout).unwrap().trim().to_string();
            println!("cargo:rustc-env=RUST_VERSION={}", rust_version);
        }
    }

    println!("cargo:rerun-if-changed=build_number.txt");
}

fn main() {
    check_package_version();
    println!("cargo:rerun-if-env-changed=CARGO_CFG_TARGET_OS");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("scarlet") {
        bundle_freeverb();
        return;
    }
    // The resident /bin/scarlet-ld provides the four dl* imports. LLD requires
    // explicit PIE/eager binding and the CLAP crate's symbol-free DSO link seed
    // to retain them as genuine dynamic imports rather than zero direct calls.
    // Every deployable artifact MUST pass audit-scarlet-host.py after linking:
    // it rejects any other unresolved symbol or unsupported ELF feature.
    for argument in [
        "-pie",
        "--dynamic-linker=/bin/scarlet-ld",
        "--export-dynamic",
        "--unresolved-symbols=ignore-all",
        "-z",
        "now",
    ] {
        println!("cargo:rustc-link-arg-bin=resonara={argument}");
        println!("cargo:rustc-link-arg-examples={argument}");
    }
}

/// Appcoat packages carry the version of the repository's appcoat.toml.
fn check_package_version() {
    let path = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../../appcoat.toml");
    println!("cargo:rerun-if-changed={}", path.display());
    let definition = std::fs::read_to_string(&path).expect("read appcoat.toml");
    let version = definition
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[app]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| line.strip_prefix("version = "))
        .expect("appcoat.toml [app] version");
    assert_eq!(
        version,
        format!("\"{}\"", std::env::var("CARGO_PKG_VERSION").unwrap()),
        "appcoat.toml and crates/resonara-app/Cargo.toml versions must match"
    );
}

fn bundle_freeverb() {
    use std::{env, fs, path::PathBuf, process::Command};
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    if !matches!(target_os.as_str(), "macos" | "linux") {
        return;
    }
    let plugin = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../../plugins/resonara-freeverb");
    for name in [
        "Cargo.toml",
        "Cargo.lock",
        "build.rs",
        "src",
        "editor",
        "../../crates/scarlet-clap-gui",
        "../shared",
    ] {
        println!("cargo:rerun-if-changed={}", plugin.join(name).display());
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let target = env::var("TARGET").unwrap();
    // A distinct target directory and no inherited jobserver tokens avoid
    // recursively waiting on the application's Cargo build lock or jobs.
    let build = out.join("freeverb-target");
    let status = Command::new(env::var_os("CARGO").unwrap())
        .args([
            "build",
            "--locked",
            "--release",
            "--jobs",
            "2",
            "--target",
            &target,
            "--manifest-path",
        ])
        .arg(plugin.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&build)
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("CARGO_MAKEFLAGS")
        .status()
        .expect("build bundled Freeverb");
    assert!(status.success(), "Bundled Freeverb build failed");
    let file = if target_os == "macos" {
        "libresonara_freeverb.dylib"
    } else {
        "libresonara_freeverb.so"
    };
    let profile = out.ancestors().nth(3).expect("Cargo profile directory");
    let directory = profile.join("plugins");
    fs::create_dir_all(&directory).unwrap();
    let temporary = directory.join("resonara-freeverb.clap.tmp");
    fs::copy(build.join(&target).join("release").join(file), &temporary).unwrap();
    if target_os == "macos" {
        let output = Command::new("otool")
            .arg("-L")
            .arg(&temporary)
            .output()
            .expect("inspect Freeverb dependencies");
        assert!(
            output.status.success(),
            "Freeverb dependency inspection failed"
        );
        for line in String::from_utf8(output.stdout).unwrap().lines().skip(2) {
            let library = line.trim().split(" (").next().unwrap();
            if library.starts_with("/nix/store/") && library.ends_with("/libiconv.2.dylib") {
                let status = Command::new("install_name_tool")
                    .args(["-change", library, "/usr/lib/libiconv.2.dylib"])
                    .arg(&temporary)
                    .status()
                    .expect("link Freeverb to system libiconv");
                assert!(status.success(), "Freeverb dependency normalization failed");
            }
        }
        let status = Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(&temporary)
            .status()
            .expect("sign bundled Freeverb");
        assert!(status.success(), "Bundled Freeverb signing failed");
    }
    fs::rename(temporary, directory.join("resonara-freeverb.clap")).unwrap();
    let mut notices = String::new();
    for name in [
        "LICENSE",
        "vendor/freeverb/LICENSE",
        "../shared/clap-sys/LICENSE-MIT",
        "../shared/clap-sys/LICENSE-CLAP",
    ] {
        println!("cargo:rerun-if-changed={}", plugin.join(name).display());
        notices.push_str(&format!(
            "=== {name} ===\n\n{}\n",
            fs::read_to_string(plugin.join(name)).unwrap()
        ));
    }
    fs::write(directory.join("resonara-freeverb.LICENSE.txt"), notices).unwrap();
}

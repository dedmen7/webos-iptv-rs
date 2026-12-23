#[cfg(not(target_arch = "wasm32"))]
use base64::{Engine as _, engine::general_purpose::STANDARD};
#[cfg(not(target_arch = "wasm32"))]
use std::{error::Error, fs, path::Path, process::Command};

#[cfg(not(target_arch = "wasm32"))]
const WASM_TOOLCHAIN: &str = "nightly-2026-11-26";

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let mut personal = None;
    let web_only = match args.next().as_deref() {
        None => false,
        Some("--web-only") => true,
        Some("--personal-imdb") => {
            let path = args
                .next()
                .ok_or("Pass a directory with title.ratings.tsv.gz and title.basics.tsv.gz")?;
            personal = Some(fs::canonicalize(path)?);
            false
        }
        Some("--help") => {
            println!(
                "cargo run --bin package -- [--web-only | --personal-imdb DIRECTORY]\nFor individual non-commercial use only, --personal-imdb reads IMDb ratings and basics, plus optional crew and principals files from DIRECTORY. Do not redistribute that package.\nBuilds the local webOS package. Install the Wasm toolchain with `rustup toolchain install {WASM_TOOLCHAIN} --profile minimal --component rust-src --target wasm32-unknown-unknown`. Install wasm-bindgen CLI 0.2.130, esbuild, and LG webOS CLI. Use --web-only to build dist/ without ares-package."
            );
            return Ok(());
        }
        Some(_) => return Err("See --help for packaging options".into()),
    };
    if args.next().is_some() {
        return Err("Unexpected packaging argument".into());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    std::env::set_current_dir(root)?;
    let dist = root.join("dist");
    fs::create_dir_all(&dist)?;
    // Older webOS engines need the standard library compiled without newer Wasm features too.
    let mut flags = vec![
        "-Ctarget-cpu=mvp".to_owned(),
        "-Ctarget-feature=+mutable-globals".to_owned(),
    ];
    // Rust panic locations can embed the build machine's home directory in both Wasm files.
    for variable in ["HOME", "USERPROFILE", "CARGO_HOME", "RUSTUP_HOME"] {
        if let Ok(path) = std::env::var(variable)
            && !path.is_empty()
        {
            flags.push(format!("--remap-path-prefix={path}=/build/{variable}"));
        }
    }
    flags.push(format!("--remap-path-prefix={}=/sierus", root.display()));
    run(Command::new("cargo")
        .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"))
        .args([
            &format!("+{WASM_TOOLCHAIN}"),
            "build",
            "--locked",
            "-Zbuild-std=panic_abort,std",
            "--lib",
            "--bin",
            "phone",
            "--release",
            "--target",
            "wasm32-unknown-unknown",
        ]))?;
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let module = target.join("wasm32-unknown-unknown/release/webos_iptv_rs.wasm");
    let bindgen = std::env::var_os("WASM_BINDGEN").unwrap_or_else(|| "wasm-bindgen".into());
    run(Command::new(bindgen)
        .args([
            "--target",
            "no-modules",
            "--no-typescript",
            "--out-name",
            "player",
            "--out-dir",
        ])
        .arg(&dist)
        .arg(module))?;
    let mut script = fs::read_to_string(dist.join("player.js"))?;
    let wasm = fs::read(dist.join("player_bg.wasm"))?;
    let encoded = STANDARD.encode(wasm);
    script.push_str(include_str!("../../web/presentation.js"));
    script.push_str(include_str!("../../web/startup.js"));
    script.push_str(&format!("\nstartOrbis('{encoded}');\n"));
    let bundle = dist.join("player.js");
    fs::write(&bundle, script)?;
    fs::remove_file(dist.join("player_bg.wasm"))?;
    let esbuild = std::env::var_os("ESBUILD").unwrap_or_else(|| "esbuild".into());
    run(Command::new(esbuild)
        .arg(&bundle)
        .args([
            "--target=chrome68",
            "--minify",
            "--allow-overwrite",
            "--log-level=warning",
        ])
        .arg(format!("--outfile={}", bundle.display())))?;
    let assets = [
        "index.html",
        "style.css",
        "viewers.svg",
        "wordmark.svg",
        "appinfo.json",
        "brand-mark.png",
        "icon.png",
        "largeIcon.png",
        "splash.png",
        "tmdb-logo.png",
        "qrcode-license.txt",
    ];
    for file in assets {
        fs::copy(root.join("web").join(file), dist.join(file))?;
    }
    let service = target.join("phone-service");
    fs::create_dir_all(&service)?;
    let service_files = [
        "package.json",
        "services.json",
        "main.js",
        "service.js",
        "match.js",
    ];
    let phone_files = [
        "index.html",
        "form.js",
        "form.css",
        "match.html",
        "match.css",
        "match-client.js",
    ];
    let phone_brand = ["icon.png", "wordmark.svg"];
    for file in phone_brand {
        fs::copy(dist.join(file), service.join(file))?;
    }
    for file in service_files {
        fs::copy(root.join("service").join(file), service.join(file))?;
    }
    for file in phone_files {
        fs::copy(root.join("phone").join(file), service.join(file))?;
    }
    let bindgen = std::env::var_os("WASM_BINDGEN").unwrap_or_else(|| "wasm-bindgen".into());
    run(Command::new(bindgen)
        .args([
            "--target",
            "no-modules",
            "--no-typescript",
            "--out-name",
            "seal",
            "--out-dir",
        ])
        .arg(&service)
        .arg(target.join("wasm32-unknown-unknown/release/phone.wasm")))?;
    if !web_only {
        let package_dir = root.join(if personal.is_some() {
            "target/personal-imdb"
        } else {
            "target/package"
        });
        fs::create_dir_all(&package_dir)?;
        let cli = std::env::var_os("ARES_PACKAGE").unwrap_or_else(|| "ares-package".into());
        let staging = target.join(format!("webos-package-{}", std::process::id()));
        fs::create_dir(&staging)?;
        let packaged = (|| {
            let app_dir = staging.join("app");
            let service_dir = staging.join("service");
            fs::create_dir(&app_dir)?;
            fs::create_dir(&service_dir)?;
            for file in assets.into_iter().chain(["player.js"]) {
                fs::copy(dist.join(file), app_dir.join(file))?;
            }
            // Keep personal ratings out of dist, the public package and all portable builds.
            if let Some(directory) = personal {
                let bytes = webos_iptv_rs::imdb::build_index(&directory)?;
                println!(
                    "Personal IMDb index ({} bytes). Do not redistribute this IPK.",
                    bytes.len()
                );
                let bundle = app_dir.join("player.js");
                let script = fs::read_to_string(&bundle)?;
                fs::write(
                    &bundle,
                    format!(
                        "window.sierusPersonalRatings='{}';\n{script}",
                        STANDARD.encode(bytes)
                    ),
                )?;
            }
            for file in service_files
                .into_iter()
                .chain(phone_files)
                .chain(phone_brand)
                .chain(["seal.js", "seal_bg.wasm"])
            {
                fs::copy(service.join(file), service_dir.join(file))?;
            }
            run(Command::new(cli)
                .arg(app_dir)
                .arg(service_dir)
                .arg("--no-minify")
                .arg("-o")
                .arg(&package_dir))
        })();
        let cleaned = fs::remove_dir_all(&staging);
        packaged?;
        cleaned?;
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn run(command: &mut Command) -> Result<(), Box<dyn Error>> {
    let status = command
        .status()
        .map_err(|error| format!("Could not start {:?}: {error}", command.get_program()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{:?} exited with {status}", command.get_program()).into())
    }
}

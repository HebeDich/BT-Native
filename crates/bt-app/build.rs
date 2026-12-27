//! Automatically stages `WebView2Loader.dll` next to `bt-app.exe` on Windows GNU builds
//! where `webview2-com-sys` dynamically links `WebView2Loader.dll`.

#[cfg(feature = "webview")]
use std::path::Path;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // Reserve 16 MiB main-thread stack on Windows (default is only 1 MiB, which
        // deeply nested unoptimized GPUI element trees can exceed in debug builds).
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            println!("cargo:rustc-link-arg-bins=/STACK:16777216");
        } else {
            println!("cargo:rustc-link-arg-bins=-Wl,--stack,16777216");
        }
        embed_windows_icon_and_version();
    }

    #[cfg(feature = "webview")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("aarch64") => "arm64",
            Ok("x86") => "x86",
            _ => "x64",
        };
        if let Ok(out_dir) = std::env::var("OUT_DIR") {
            let out_path = PathBuf::from(&out_dir);
            // Walk up to target/<profile>/
            if let Some(profile_dir) = find_profile_dir(&out_path) {
                let build_dir = profile_dir.join("build");
                if let Some(dll) = find_webview2_loader(&build_dir, arch) {
                    let dest = profile_dir.join("WebView2Loader.dll");
                    let _ = std::fs::copy(&dll, &dest);
                }
            }
        }
    }
}

#[cfg(feature = "webview")]
fn find_profile_dir(out_dir: &Path) -> Option<PathBuf> {
    for ancestor in out_dir.ancestors() {
        if ancestor.file_name().is_some_and(|n| n == "build") {
            return ancestor.parent().map(Path::to_path_buf);
        }
    }
    None
}

#[cfg(feature = "webview")]
fn find_webview2_loader(build_dir: &Path, arch: &str) -> Option<PathBuf> {
    let entries = std::fs::read_dir(build_dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("webview2-com-sys") {
            continue;
        }
        // Check both Cargo layouts: build/webview2-com-sys-<hash>/out/<arch>/ and build/webview2-com-sys/<hash>/out/<arch>/
        let direct = entry.path().join("out").join(arch).join("WebView2Loader.dll");
        if direct.is_file() {
            return Some(direct);
        }
        if let Ok(sub) = std::fs::read_dir(entry.path()) {
            for s in sub.flatten() {
                let nested = s.path().join("out").join(arch).join("WebView2Loader.dll");
                if nested.is_file() {
                    return Some(nested);
                }
            }
        }
    }
    None
}

fn embed_windows_icon_and_version() {
    let Ok(manifest_dir) = std::env::var("CARGO_MANIFEST_DIR") else {
        return;
    };
    let Ok(out_dir) = std::env::var("OUT_DIR") else {
        return;
    };
    let icon_path = PathBuf::from(&manifest_dir)
        .join("..")
        .join("..")
        .join("assets")
        .join("icon")
        .join("app.ico");
    let Ok(icon_canon) = std::fs::canonicalize(&icon_path) else {
        return;
    };
    println!("cargo:rerun-if-changed={}", icon_path.display());

    // Strip `\\?\` verbatim prefix so windres / rc can open the icon path cleanly
    let clean_icon = icon_canon
        .to_string_lossy()
        .trim_start_matches(r"\\?\")
        .replace('\\', "/");

    let rc_path = PathBuf::from(&out_dir).join("bt_app_res.rc");
    let res_obj = PathBuf::from(&out_dir).join("bt_app_res.o");
    let pkg_ver = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".into());
    let major = std::env::var("CARGO_PKG_VERSION_MAJOR").unwrap_or_else(|_| "0".into());
    let minor = std::env::var("CARGO_PKG_VERSION_MINOR").unwrap_or_else(|_| "1".into());
    let patch = std::env::var("CARGO_PKG_VERSION_PATCH").unwrap_or_else(|_| "0".into());
    let rc_content = format!(
        r#"1 ICON "{clean_icon}"
1 VERSIONINFO
FILEVERSION {major},{minor},{patch},0
PRODUCTVERSION {major},{minor},{patch},0
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904b0"
        BEGIN
            VALUE "CompanyName", "BT-Native Project"
            VALUE "FileDescription", "BT-Native Multi-Server SSH, SFTP & Panel Workbench"
            VALUE "FileVersion", "{pkg_ver}"
            VALUE "InternalName", "bt-app"
            VALUE "OriginalFilename", "bt-app.exe"
            VALUE "ProductName", "BT-Native"
            VALUE "ProductVersion", "{pkg_ver}"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );
    if std::fs::write(&rc_path, rc_content).is_err() {
        return;
    }

    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let res_file = PathBuf::from(&out_dir).join("bt_app_res.res");
        let ok = std::process::Command::new("rc.exe")
            .args(["/nologo", "/fo"])
            .arg(&res_file)
            .arg(&rc_path)
            .status()
            .is_ok_and(|s| s.success());
        if ok && res_file.is_file() {
            println!("cargo:rustc-link-arg-bins={}", res_file.display());
        }
    } else {
        for tool in ["x86_64-w64-mingw32-windres", "llvm-windres", "windres"] {
            let ok = std::process::Command::new(tool)
                .arg(&rc_path)
                .arg("-O")
                .arg("coff")
                .arg("-o")
                .arg(&res_obj)
                .status()
                .is_ok_and(|s| s.success());
            if ok && res_obj.is_file() {
                println!("cargo:rustc-link-arg-bins={}", res_obj.display());
                break;
            }
        }
    }
}

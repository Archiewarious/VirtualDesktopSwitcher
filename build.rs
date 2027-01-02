use std::{env, fs, path::Path};

// Icons, manifest and version details; the version number comes from Cargo.toml
fn main() {
    let var = |name: &str| env::var(name).unwrap();
    let version = var("CARGO_PKG_VERSION");
    let numbers = format!(
        "{},{},{},0",
        var("CARGO_PKG_VERSION_MAJOR"),
        var("CARGO_PKG_VERSION_MINOR"),
        var("CARGO_PKG_VERSION_PATCH")
    );
    let assets = Path::new(&var("CARGO_MANIFEST_DIR")).join("assets");
    let asset = |name: &str| assets.join(name).display().to_string().replace('\\', "/");

    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON "{}"
2 ICON "{}"
1 24 "{}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Virtual Desktop Switcher"
      VALUE "FileVersion", "{version}"
      VALUE "LegalCopyright", "(c) 2026 Archiewarious, PolyForm Noncommercial 1.0.0"
      VALUE "OriginalFilename", "VirtualDesktopSwitcher.exe"
      VALUE "ProductName", "Virtual Desktop Switcher"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        asset("app.ico"),
        asset("paused.ico"),
        asset("app.manifest"),
    );
    let path = Path::new(&var("OUT_DIR")).join("app.rc");
    fs::write(&path, rc).unwrap();
    embed_resource::compile(&path, embed_resource::NONE).manifest_required().unwrap();
    println!("cargo:rerun-if-changed=assets");
    println!("cargo:rerun-if-changed=build.rs");
}

fn main() {
    println!("cargo:rerun-if-env-changed=LACRIMA_RELEASE_COMMIT");
    let version = match std::env::var("LACRIMA_RELEASE_COMMIT") {
        Ok(commit) => {
            assert!(matches!(commit.len(), 40 | 64) && commit.bytes().all(|c| c.is_ascii_hexdigit()),
                "LACRIMA_RELEASE_COMMIT must be a full Git commit ID");
            commit[..7].to_ascii_lowercase()
        }
        Err(std::env::VarError::NotPresent) => "Development build".into(),
        Err(e) => panic!("Invalid release commit: {e}"),
    };
    println!("cargo:rustc-env=LACRIMA_BUILD_VERSION={version}");
    println!("cargo:rerun-if-changed=assets/app-icon.rc");
    println!("cargo:rerun-if-changed=assets/app-icon.ico");
    let mut resource = std::path::PathBuf::from("assets/app-icon.rc");
    if let Ok(commit) = std::env::var("LACRIMA_RELEASE_COMMIT") {
        let date = std::process::Command::new("git").args(["show", "-s", "--format=%ct", &commit])
            .output().expect("Read release commit date");
        assert!(date.status.success(), "Release commit not found");
        let stamp: u32 = std::str::from_utf8(&date.stdout).unwrap().trim().parse().expect("Invalid release date");
        let icon = std::fs::canonicalize("assets/app-icon.ico").unwrap();
        let icon = icon.to_str().unwrap().trim_start_matches(r"\\?\").replace('\\', "/");
        let high = stamp >> 16;
        let low = stamp & 0xffff;
        let contents = format!(r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION 1,0,{high},{low}
PRODUCTVERSION 1,0,{high},{low}
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileVersion", "1.0.{high}.{low}\0"
      VALUE "ProductName", "Lacrima\0"
      VALUE "OriginalFilename", "lacrima.exe\0"
      VALUE "ProductVersion", "{version}\0"
      VALUE "FileDescription", "Lacrima Mod Manager\0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#);
        resource = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("lacrima-release.rc");
        std::fs::write(&resource, contents).expect("Write Windows release metadata");
    }
    embed_resource::compile(&resource, embed_resource::NONE)
        .manifest_required()
        .expect("Could not embed the Windows app icon");
}

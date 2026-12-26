use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/tokn.rc");
    println!("cargo:rerun-if-changed=assets/tokn.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let resource = if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // Cargo also runs outside a Visual Studio developer shell.
        let rc = find_msvc_tools::find_windows_sdk(&env::var("TARGET").unwrap())
            .and_then(|sdk| sdk.path().map(|p| p.join("rc.exe")).find(|p| p.is_file()))
            .unwrap_or_else(|| "rc.exe".into());
        let res = out.join("tokn.res");
        let status = Command::new(rc)
            .args(["/nologo", "/fo"])
            .arg(&res)
            .arg("assets/tokn.rc")
            .status()
            .expect("Windows SDK resource compiler (rc.exe) is required");
        assert!(status.success(), "rc.exe could not compile the Tokn icon");
        res
    } else {
        println!("cargo:rerun-if-env-changed=WINDRES");
        let obj = out.join("tokn-icon.o");
        let status = Command::new(env::var_os("WINDRES").unwrap_or_else(|| "windres".into()))
            .args(["-i", "assets/tokn.rc", "-O", "coff", "-o"])
            .arg(&obj)
            .status()
            .expect("MinGW resource compiler (windres) is required");
        assert!(status.success(), "windres could not compile the Tokn icon");
        obj
    };
    println!("cargo:rustc-link-arg-bin=tokn={}", resource.display());
}

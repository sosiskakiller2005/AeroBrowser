use std::{env, path::PathBuf, process::Command};

fn compiler() -> PathBuf {
    if let Some(rc) = env::var_os("RC") {
        return rc.into();
    }
    let sdk = env::var_os("WindowsSdkDir")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap_or_default())
                .join("Windows Kits/10")
        });
    sdk.join("bin")
        .read_dir()
        .into_iter()
        .flatten()
        .flatten()
        .map(|dir| dir.path().join("x64/rc.exe"))
        .filter(|p| p.is_file())
        .max()
        .unwrap_or_else(|| "rc.exe".into())
}
fn main() {
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=WindowsSdkDir");
    println!("cargo:rerun-if-changed=assets/AeroBrowser.ico");
    println!("cargo:rerun-if-changed=assets/AeroBrowser.rc");
    let res = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("AeroBrowser.res");
    let rc = compiler();
    let status = Command::new(&rc)
        .current_dir("assets")
        .args(["/nologo", "/fo"])
        .arg(&res)
        .arg("AeroBrowser.rc")
        .status()
        .expect("Windows SDK rc.exe required (set RC)");
    assert!(
        status.success(),
        "Failed to compile AeroBrowser.rc with {}",
        rc.display()
    );
    println!("cargo:rustc-link-arg={}", res.display());
}

//! Icon and version details, as shown by Task Manager and the list of startup apps, and the manifest.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    println!("cargo:rerun-if-changed=../../assets/command-center.manifest");
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("../../assets/icon.ico");
    resource.set_manifest_file("../../assets/command-center.manifest");
    resource.set("FileDescription", "command-center");
    resource.set("ProductName", "command-center");
    resource.compile().expect("the Windows SDK's resource compiler is needed");
}

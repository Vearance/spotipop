use std::env;

fn main() {
    slint_build::compile("ui/main.slint").expect("Slint UI compilation failed");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=resources/spotipop.ico");
        winres::WindowsResource::new()
            .set_icon("resources/spotipop.ico")
            .compile()
            .expect("failed to embed the SpotiPop Windows icon resource");
    }
}

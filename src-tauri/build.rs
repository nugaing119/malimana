fn main() {
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rerun-if-changed=../native/macos-close.m");
        println!("cargo:rerun-if-changed=../native/macos-report.m");
        println!("cargo:rerun-if-changed=../native/macos-live-audio.m");
        println!("cargo:rerun-if-changed=../native/macos-selection.m");
        println!("cargo:rerun-if-changed=../native/macos-captions.m");
        println!("cargo:rerun-if-changed=../native/macos-caption-shortcuts.m");
        println!("cargo:rerun-if-changed=Info.plist");
        println!("cargo:rerun-if-changed=../native/macos-live-power.m");
        println!("cargo:rerun-if-changed=../native/macos-recording.m");
        for framework in [
            "AudioToolbox",
            "IOKit",
            "AppKit",
            "Carbon",
            "ApplicationServices",
            "AVFoundation",
            "CoreFoundation",
            "CoreGraphics",
            "ImageIO",
            "CoreText",
            "CoreMedia",
            "Foundation",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        println!("cargo:rustc-link-lib=objc");
        println!("cargo:rustc-link-arg=-Wl,-weak_framework,ScreenCaptureKit");
        cc::Build::new()
            .file("../native/macos-recording.m")
            .file("../native/macos-close.m")
            .file("../native/macos-report.m")
            .file("../native/macos-live-audio.m")
            .file("../native/macos-live-power.m")
            .file("../native/macos-selection.m")
            .file("../native/macos-captions.m")
            .file("../native/macos-caption-shortcuts.m")
            .flag("-fobjc-arc")
            .compile("malimana_quit");
    }
    tauri_build::build();
}

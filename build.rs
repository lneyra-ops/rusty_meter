fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows" {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/railmeter.ico");
        res.set("ProductName", "RailMeter");
        res.set("FileDescription", "RailMeter");
        res.set("CompanyName", "Luiggy Neyra || Dibary Belmopan");
        res.set(
            "LegalCopyright",
            "RailMeter by Luiggy Neyra || Dibary Belmopan. Based on RustyMeter, (c) 2025 Markus Krause, MIT license.",
        );
        #[cfg(target_env = "gnu")]
        res.set_toolkit_path("/usr/bin")
            .set_windres_path("x86_64-w64-mingw32-windres");
        res.compile().expect("Failed to compile Windows resource");
    }
}

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/orvyn.ico");
        res.set("ProductName", "ORVYN");
        res.set("FileDescription", "ORVYN Setup");
        res.set("LegalCopyright", "© 2026 ORVYN");
        res.set_manifest_file("assets/orvyn-setup.manifest");
        res.compile().expect("failed to compile Windows icon resource");
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
            let out = std::env::var("OUT_DIR").expect("OUT_DIR");
            // GCC 16 сам подключает default-manifest.o, из-за чего в exe попадают
            // два манифеста. Убираем только эту строку из спецификации линковки.
            let specs = std::path::Path::new(&out).join("no-default-manifest.specs");
            let text = "*endfile:\n\
                %{mdaz-ftz:crtfastmath.o%s;Ofast|ffast-math|funsafe-math-optimizations:%{!shared:%{!mno-daz-ftz:crtfastmath.o%s}}}    \
                %{fvtable-verify=none:%s;     fvtable-verify=preinit:vtv_end.o%s;     fvtable-verify=std:vtv_end.o%s}   crtend.o%s\n";
            std::fs::write(&specs, text).expect("failed to write linker specs");
            println!("cargo:rustc-link-arg=-specs={}", specs.display());
            // winres создаёт libresource.a, но GNU-линкеру надёжнее передать объект напрямую.
            let obj = std::path::Path::new(&out).join("resource.o");
            println!("cargo:rustc-link-arg={}", obj.display());
        }
    }
}

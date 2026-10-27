fn main() {
    let target = std::env::var("TARGET").unwrap();
    if target.contains("linux") {
        // SONAME is necessary for wpilib to function
        println!("cargo:rustc-link-arg=-Wl,-soname,libreduxfifo.so");
    }
}

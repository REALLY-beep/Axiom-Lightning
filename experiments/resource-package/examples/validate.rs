use std::{env, path::Path, process};

fn main() {
    let mut args = env::args_os().skip(1);
    let Some(path) = args.next() else {
        eprintln!("Usage: validate PACKAGE_DIRECTORY");
        process::exit(2);
    };
    if args.next().is_some() {
        eprintln!("Expected one package directory");
        process::exit(2);
    }
    match lightning_resource_package_prototype::validate(Path::new(&path)) {
        Ok(package) => println!(
            "Valid package: {} CSS bytes, {} assets",
            package.stylesheet.len(),
            package.assets.len()
        ),
        Err(error) => {
            eprintln!("Invalid package: {error}");
            process::exit(1);
        }
    }
}

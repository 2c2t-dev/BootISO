fn main() -> std::io::Result<()> {
    for d in bootiso_disks::list()? {
        println!("{d:?}");
    }
    Ok(())
}

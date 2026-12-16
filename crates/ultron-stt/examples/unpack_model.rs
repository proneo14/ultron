//! Extract a `.tar.bz2` model archive: `unpack_model ARCHIVE DEST_DIR`.
//!
//! Called by `scripts/fetch-models.ps1` after the SHA-256 check, because the
//! `tar.exe` that ships with Windows 10 cannot decompress bzip2.
//! `Entry::unpack_in` refuses paths that would escape `DEST_DIR`.

use std::fs::File;
use std::io::BufReader;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [archive, dest] = args.as_slice() else {
        eprintln!("usage: unpack_model ARCHIVE.tar.bz2 DEST_DIR");
        std::process::exit(2);
    };
    std::fs::create_dir_all(dest)?;
    let reader = bzip2::read::BzDecoder::new(BufReader::new(File::open(archive)?));
    let mut tar = tar::Archive::new(reader);
    let mut count = 0usize;
    for entry in tar.entries()? {
        let mut entry = entry?;
        if !entry.unpack_in(dest)? {
            return Err(format!("refusing unsafe path {:?}", entry.path()?).into());
        }
        count += 1;
    }
    eprintln!("extracted {count} entries into {dest}");
    Ok(())
}

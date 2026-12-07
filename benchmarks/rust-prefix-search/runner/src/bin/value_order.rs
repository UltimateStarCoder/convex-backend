use std::io::{
    self,
    BufWriter,
    Write,
};

use prefix_runner::art::ART;

fn write_values(out: &mut impl Write, tree: &ART<Vec<u8>, usize>) -> io::Result<()> {
    for value in tree.iter_values() {
        write!(out, "{value} ")?;
    }
    writeln!(out)
}

fn main() -> io::Result<()> {
    let mut out = BufWriter::new(io::stdout().lock());
    let mut tree = ART::new();
    let mut keys = vec![b"".to_vec(), b"fixed".to_vec(), b"fixed-prefix".to_vec()];
    for i in 0..256usize {
        let byte = i.wrapping_mul(73) as u8;
        for depth in [1, 3, 5] {
            let mut key = b"fixed-prefix".to_vec();
            key.extend(std::iter::repeat_n(byte, depth));
            keys.push(key);
        }
    }
    for (index, key) in keys.iter().enumerate() {
        tree.insert(key.clone(), index);
        write_values(&mut out, &tree)?;
    }
    let snapshot = tree.clone();
    for offset in [1, 2, 0] {
        for key in keys.iter().skip(offset).step_by(3) {
            tree.remove(key);
            write_values(&mut out, &tree)?;
        }
    }
    write_values(&mut out, &snapshot)?;
    out.flush()
}

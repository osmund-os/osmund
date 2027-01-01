//! For the programs that turn published weights into our own file: reading the one (safetensors), writing the other.

use std::collections::BTreeSet;
use std::error::Error;
use std::fs;
use std::io::Write;
use std::path::Path;

use serde_json::{json, Map, Value};

use crate::maths::{to_8_bits, BLOCK};
use crate::weights::{ALIGN, MAGIC};

pub struct Published {
    bytes: Vec<u8>,
    pub about: Value,
    data: usize,
    pub used: BTreeSet<String>,
}

pub type Done<T> = Result<T, Box<dyn Error>>;

impl Published {
    pub fn open(path: &Path) -> Done<Self> {
        let bytes = fs::read(path)?;
        let n = usize::try_from(u64::from_le_bytes(*bytes.first_chunk().ok_or("too short")?))?;
        let about = serde_json::from_slice(bytes.get(8..8 + n).ok_or("too short")?)?;
        Ok(Self {
            bytes,
            about,
            data: 8 + n,
            used: BTreeSet::new(),
        })
    }
    pub fn get(&mut self, name: &str) -> Done<(Vec<usize>, Vec<f32>)> {
        let t = &self.about[name];
        let half = t["dtype"] == "BF16";
        if t["dtype"] != "F32" && !half {
            return Err(format!("{name}: missing, or of a kind this can't read").into());
        }
        let list = |v: &Value| -> Vec<usize> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|n| usize::try_from(n.as_u64()?).ok())
                .collect()
        };
        let (shape, at) = (list(&t["shape"]), list(&t["data_offsets"]));
        let b = self
            .bytes
            .get(self.data + at[0]..self.data + at[1])
            .ok_or("offsets")?;
        self.used.insert(name.to_string());
        let all = if half {
            // The first two bytes of the same number in four
            b.as_chunks::<2>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes([0, 0, b[0], b[1]]))
                .collect()
        } else {
            b.as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect()
        };
        Ok((shape, all))
    }

    /// Parts that were never asked for: a mistake in the program, or another model than it thinks
    pub fn left(&self) -> Vec<&String> {
        let all = self.about.as_object().into_iter().flatten().map(|x| x.0);
        all.filter(|k| *k != "__metadata__" && !self.used.contains(*k))
            .collect()
    }
}

pub struct Ours {
    parts: Map<String, Value>,
    data: Vec<u8>,
    /// Parts with one of these in their names stay as they are
    float: Vec<String>,
}

impl Ours {
    pub fn new(float: Vec<String>) -> Self {
        Self {
            parts: Map::new(),
            data: Vec::new(),
            float,
        }
    }

    pub fn put(
        &mut self,
        name: &str,
        rows: usize,
        cols: usize,
        kind: &str,
        b: impl IntoIterator<Item = u8>,
    ) {
        assert!(!self.parts.contains_key(name), "{name} is there already");
        self.data.resize(self.data.len().next_multiple_of(ALIGN), 0);
        self.parts
            .insert(name.into(), json!([self.data.len(), rows, cols, kind]));
        self.data.extend(b);
    }
    pub fn floats(&mut self, name: &str, rows: usize, cols: usize, x: &[f32]) {
        self.put(
            name,
            rows,
            cols,
            "f32",
            x.iter().flat_map(|v| v.to_le_bytes()),
        );
    }
    pub fn matrix(&mut self, name: &str, rows: usize, cols: usize, x: &[f32]) {
        let name = format!("{name}.weight");
        if self.float.iter().any(|f| name.contains(f)) {
            return self.floats(&name, rows, cols, x);
        }
        let (mut small, mut steps) = (
            Vec::with_capacity(rows * cols.next_multiple_of(BLOCK)),
            Vec::new(),
        );
        x.chunks_exact(cols)
            .for_each(|row| to_8_bits(row, &mut small, &mut steps));
        let mut b: Vec<u8> = small.into_iter().map(i8::cast_unsigned).collect();
        b.extend(steps.iter().flat_map(|v| v.to_le_bytes()));
        self.put(&name, rows, cols, "i8", b);
    }

    /// Writes the file. `about` says what it is, and gets the list of parts.
    pub fn save(self, mut about: Value, out: &str) -> Done<()> {
        about["parts"] = Value::Object(self.parts);
        let about = serde_json::to_vec(&about)?;
        let mut f = fs::File::create(out)?;
        f.write_all(MAGIC)?;
        f.write_all(&u32::try_from(about.len())?.to_le_bytes())?;
        f.write_all(&about)?;
        f.write_all(&vec![
            0;
            (12 + about.len()).next_multiple_of(ALIGN)
                - 12
                - about.len()
        ])?;
        f.write_all(&self.data)?;
        println!("{out}: {} bytes", self.data.len());
        Ok(())
    }
}

use super::Project;
use serde::Serialize;
use std::fs;
use std::io::{self, Write};

#[derive(Clone, Copy)]
pub struct Size {
    pub sources: usize,
    pub source_bytes: u64,
}

impl Project {
    pub fn padded(provider: &str) -> io::Result<Self> {
        Self::with_sources(provider, 5000)
    }

    pub fn with_sources(provider: &str, sources: usize) -> io::Result<Self> {
        let count = sources
            .checked_sub(6)
            .filter(|n| *n >= 2)
            .ok_or_else(|| io::Error::other("padding needs at least two files"))?;
        let mut project = Self::new(provider)?;
        let root = project.root();
        let a = root.join("a.ts");
        writeln!(
            fs::OpenOptions::new().append(true).open(&a)?,
            "import \"./dep/d0\";"
        )?;
        let mut source_bytes = a.metadata()?.len() + root.join("b.ts").metadata()?.len();
        fs::create_dir(root.join("dep"))?;
        for (i, text) in [
            "import \"./d1\";\n",
            "export { dependency } from \"./d2\";\n",
            "import \"./d3\";\nexport function dependency(x) { return x; }\n",
            "import \"./d1\";\n",
        ]
        .iter()
        .enumerate()
        {
            fs::write(root.join(format!("dep/d{i}.ts")), text)?;
            source_bytes += text.len() as u64;
        }
        for i in 0..count {
            let folder = root.join(format!("pad/{:03}", i / 50));
            if i.is_multiple_of(50) {
                fs::create_dir_all(&folder)?;
            }
            let text = padding(i, count);
            fs::write(folder.join(format!("f{i:04}.ts")), &text)?;
            source_bytes += text.len() as u64;
        }
        project.size = Some(Size {
            sources,
            source_bytes,
        });
        Ok(project)
    }
}

fn padding(i: usize, count: usize) -> String {
    use std::fmt::Write;

    // Keep the padding graph disconnected from the edited file and its dependencies.
    let other = if i.is_multiple_of(50) && i + 1 < count {
        i + 1
    } else {
        i - 1
    };
    let mut text = format!(
        "// Synthetic padding.\nimport \"../{:03}/f{other:04}\";\n",
        other / 50
    );
    for j in 0..3 {
        writeln!(
            text,
            r#"
export function pad_{i}_{j}(value, limit) {{
  const start = Math.abs(value);
  if (start === 0) {{
    return limit;
  }}
  const next = Math.floor(start / 2);
  if (next > limit) {{
    return Math.min(next, start);
  }}
  if (next < 1) {{
    return Math.max(1, limit);
  }}
  return next;
}}"#
        )
        .unwrap();
    }
    text
}

#[derive(Serialize)]
pub struct Cpu {
    pub samples: usize,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub resolution_ms: u8,
}

/// Remove only the final POSIX time report. Earlier bytes belong to the hook.
pub fn cpu_ms(stderr: &mut Vec<u8>) -> Option<f64> {
    let mut end = stderr.len();
    let mut total = 0.0;
    for label in ["sys", "user", "real"] {
        let bytes = stderr[..end].strip_suffix(b"\n")?;
        let start = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let mut fields = std::str::from_utf8(&bytes[start..])
            .ok()?
            .split_ascii_whitespace();
        if fields.next()? != label {
            return None;
        }
        let value = fields.next()?;
        if fields.next().is_some() || !value.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            return None;
        }
        let seconds = value.parse::<f64>().ok()?;
        if !seconds.is_finite() {
            return None;
        }
        if label != "real" {
            total += seconds;
        }
        end = start;
    }
    stderr.truncate(end);
    Some((total * 1000.0).round())
}

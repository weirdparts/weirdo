//! CSV tables with Python `csv.DictReader` semantics (excel dialect).

use anyhow::{Context, Result, anyhow};
use std::path::Path;

/// A parsed CSV file. Field text is stored contiguously; rows index into it.
pub struct Table {
    pub header: Vec<String>,
    text: String,
    fields: Vec<(u32, u32)>,
    rows: Vec<(u32, u32)>,
}

/// One data row. Missing trailing fields read as `None`, as `DictReader` fills them.
#[derive(Clone, Copy)]
pub struct Row<'a> {
    table: &'a Table,
    fields: &'a [(u32, u32)],
}

impl<'a> Row<'a> {
    /// `row.get(name)`: `None` for an unknown column or a short row.
    pub fn get(&self, name: &str) -> Option<&'a str> {
        let index = self.table.column(name)?;
        self.field(index)
    }

    /// `row[name]`, failing on an unknown column or a short row.
    pub fn req(&self, name: &str) -> Result<&'a str> {
        self.get(name)
            .ok_or_else(|| anyhow!("csv row has no field {name:?}"))
    }

    /// `row[name]` where a missing column or short row reads as "".
    pub fn s(&self, name: &str) -> &'a str {
        self.get(name).unwrap_or("")
    }

    pub fn field(&self, index: usize) -> Option<&'a str> {
        let &(start, end) = self.fields.get(index)?;
        Some(&self.table.text[start as usize..end as usize])
    }

    pub fn len(&self) -> usize {
        self.fields.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    /// Fields beyond the header (DictReader's `None` restkey).
    pub fn has_extra(&self) -> bool {
        self.fields.len() > self.table.header.len()
    }

    pub fn values(&self) -> impl Iterator<Item = &'a str> + '_ {
        (0..self.fields.len()).map(|index| self.field(index).unwrap())
    }
}

impl Table {
    pub fn read(path: &Path) -> Result<Table> {
        let raw = std::fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
        let text =
            String::from_utf8(raw).with_context(|| format!("{} is not UTF-8", path.display()))?;
        Ok(Table::parse(&text))
    }

    /// Parse as `csv.DictReader(open(path, newline=""))`; a UTF-8 BOM stays part of the first name.
    pub fn parse(source: &str) -> Table {
        let mut text = String::with_capacity(source.len());
        let mut fields: Vec<(u32, u32)> = Vec::with_capacity(source.len() / 6);
        let mut records: Vec<(u32, u32)> = Vec::new();
        scan(source, &mut text, &mut fields, &mut records);
        let mut header = Vec::new();
        let mut rows = Vec::with_capacity(records.len());
        for (index, &(start, end)) in records.iter().enumerate() {
            if index == 0 {
                header = fields[start as usize..end as usize]
                    .iter()
                    .map(|&(a, b)| text[a as usize..b as usize].to_string())
                    .collect();
                continue;
            }
            if start != end {
                rows.push((start, end));
            }
        }
        Table {
            header,
            text,
            fields,
            rows,
        }
    }

    pub fn has_column(&self, name: &str) -> bool {
        self.column(name).is_some()
    }

    /// The column index of `name`; DictReader maps a duplicated name to its last column.
    pub fn column(&self, name: &str) -> Option<usize> {
        self.header.iter().rposition(|column| column == name)
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn row(&self, index: usize) -> Row<'_> {
        let (start, end) = self.rows[index];
        Row {
            table: self,
            fields: &self.fields[start as usize..end as usize],
        }
    }

    pub fn rows(&self) -> impl Iterator<Item = Row<'_>> + '_ {
        (0..self.rows.len()).map(|index| self.row(index))
    }
}

/// `csv.reader` records (excel dialect). An empty line yields an empty record.
pub fn parse_records(source: &str) -> Vec<Vec<String>> {
    let mut text = String::new();
    let mut fields = Vec::new();
    let mut records = Vec::new();
    scan(source, &mut text, &mut fields, &mut records);
    records
        .iter()
        .map(|&(start, end)| {
            fields[start as usize..end as usize]
                .iter()
                .map(|&(a, b)| text[a as usize..b as usize].to_string())
                .collect()
        })
        .collect()
}

fn scan(
    source: &str,
    text: &mut String,
    fields: &mut Vec<(u32, u32)>,
    records: &mut Vec<(u32, u32)>,
) {
    let bytes = source.as_bytes();
    let n = bytes.len();
    let mut index = 0;
    let mut record_start = fields.len() as u32;
    let mut at_record_start = true;
    let newline = |index: usize| -> usize {
        if bytes[index] == b'\r' && index + 1 < n && bytes[index + 1] == b'\n' {
            2
        } else {
            1
        }
    };
    while index < n {
        let c = bytes[index];
        if at_record_start && (c == b'\n' || c == b'\r') {
            index += newline(index);
            records.push((record_start, record_start));
            continue;
        }
        at_record_start = false;
        let field_start = text.len() as u32;
        if c == b'"' {
            index += 1;
            while index < n {
                let start = index;
                while index < n && bytes[index] != b'"' {
                    index += 1;
                }
                text.push_str(&source[start..index]);
                if index >= n {
                    break;
                }
                if index + 1 < n && bytes[index + 1] == b'"' {
                    text.push('"');
                    index += 2;
                } else {
                    index += 1;
                    break;
                }
            }
        }
        let start = index;
        while index < n && !matches!(bytes[index], b',' | b'\n' | b'\r') {
            index += 1;
        }
        text.push_str(&source[start..index]);
        fields.push((field_start, text.len() as u32));
        if index >= n {
            records.push((record_start, fields.len() as u32));
            return;
        }
        if bytes[index] == b',' {
            index += 1;
            if index >= n {
                let at = text.len() as u32;
                fields.push((at, at));
                records.push((record_start, fields.len() as u32));
                return;
            }
        } else {
            index += newline(index);
            records.push((record_start, fields.len() as u32));
            record_start = fields.len() as u32;
            at_record_start = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dict_reader_semantics() {
        let table = Table::parse("a,b,c\n1,\"x,\"\"y\"\"\",3\n\n4,5\r\n6,7,8,9\n");
        assert_eq!(table.len(), 3);
        let row = table.row(0);
        assert_eq!(row.get("b"), Some("x,\"y\""));
        let short = table.row(1);
        assert_eq!(short.get("c"), None);
        assert!(table.row(2).has_extra());
    }
}

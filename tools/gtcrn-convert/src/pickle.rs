//! A restricted reader for the pickle inside a PyTorch checkpoint.
//!
//! It is a data parser, not a pickle VM: it knows the opcodes torch.save writes for a state
//! dict, builds plain values, and refuses everything else. The only globals it accepts are
//! the tensor rebuild function, `OrderedDict` and the float and long storage types, and the
//! only calls it makes are building a tensor description and an empty dict. Nothing from the
//! file is ever executed.

use std::collections::HashMap;

#[derive(Clone, Debug)]
#[allow(dead_code)] // parsed values that the converter does not read
pub enum Value {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Tuple(Vec<Value>),
    List(Vec<Value>),
    Dict(Vec<(Value, Value)>),
    Mark,
    Global(Global),
    Storage { key: String, dtype: Dtype },
    Tensor(Tensor),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Global {
    RebuildTensor,
    OrderedDict,
    Storage(Dtype),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dtype {
    F32,
    I64,
}

/// Where a tensor's values are: a storage file, an offset, a shape and strides (in elements).
#[derive(Clone, Debug)]
pub struct Tensor {
    pub key: String,
    pub dtype: Dtype,
    pub offset: usize,
    pub shape: Vec<usize>,
    pub stride: Vec<usize>,
}

fn err<T>(msg: impl Into<String>) -> Result<T, String> {
    Err(msg.into())
}

fn as_usize(v: &Value) -> Result<usize, String> {
    match v {
        Value::Int(i) if *i >= 0 => Ok(*i as usize),
        other => err(format!("expected a size, got {other:?}")),
    }
}

fn as_usizes(v: &Value) -> Result<Vec<usize>, String> {
    match v {
        Value::Tuple(t) => t.iter().map(as_usize).collect(),
        other => err(format!("expected a tuple of sizes, got {other:?}")),
    }
}

struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.p.checked_add(n).filter(|e| *e <= self.d.len());
        let Some(end) = end else {
            return err("pickle ends early");
        };
        let s = &self.d[self.p..end];
        self.p = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn line(&mut self) -> Result<String, String> {
        let rest = &self.d[self.p..];
        let n = rest
            .iter()
            .position(|b| *b == b'\n')
            .ok_or("unterminated line")?;
        let s = String::from_utf8(rest[..n].to_vec()).map_err(|e| e.to_string())?;
        self.p += n + 1;
        Ok(s)
    }
}

/// Parses `data.pkl` into one value.
pub fn parse(data: &[u8]) -> Result<Value, String> {
    let mut r = Reader { d: data, p: 0 };
    let mut stack: Vec<Value> = Vec::new();
    let mut memo: HashMap<u32, Value> = HashMap::new();

    fn pop(stack: &mut Vec<Value>) -> Result<Value, String> {
        stack.pop().ok_or_else(|| "stack underflow".to_string())
    }
    fn pop_mark(stack: &mut Vec<Value>) -> Result<Vec<Value>, String> {
        let i = stack
            .iter()
            .rposition(|v| matches!(v, Value::Mark))
            .ok_or("no mark")?;
        let items = stack.split_off(i + 1);
        stack.pop();
        Ok(items)
    }
    fn set_items(stack: &mut [Value], items: Vec<Value>) -> Result<(), String> {
        let Some(Value::Dict(d)) = stack.last_mut() else {
            return err("SETITEMS on something that is not a dict");
        };
        if !items.len().is_multiple_of(2) {
            return err("odd SETITEMS");
        }
        let mut it = items.into_iter();
        while let (Some(k), Some(v)) = (it.next(), it.next()) {
            d.push((k, v));
        }
        Ok(())
    }

    loop {
        let op = r.u8()?;
        match op {
            0x80 => {
                r.u8()?; // PROTO
            }
            b'.' => return pop(&mut stack),
            b'}' => stack.push(Value::Dict(Vec::new())),
            b']' => stack.push(Value::List(Vec::new())),
            b')' => stack.push(Value::Tuple(Vec::new())),
            b'N' => stack.push(Value::None),
            0x88 => stack.push(Value::Bool(true)),
            0x89 => stack.push(Value::Bool(false)),
            b'(' => stack.push(Value::Mark),
            b'K' => stack.push(Value::Int(r.u8()? as i64)),
            b'M' => stack.push(Value::Int(r.u16()? as i64)),
            b'J' => stack.push(Value::Int(r.u32()? as i32 as i64)),
            b'G' => {
                let b = r.take(8)?;
                let mut a = [0u8; 8];
                a.copy_from_slice(b);
                stack.push(Value::Float(f64::from_be_bytes(a)));
            }
            b'X' => {
                let n = r.u32()? as usize;
                let s = String::from_utf8(r.take(n)?.to_vec()).map_err(|e| e.to_string())?;
                stack.push(Value::Str(s));
            }
            0x8c => {
                let n = r.u8()? as usize;
                let s = String::from_utf8(r.take(n)?.to_vec()).map_err(|e| e.to_string())?;
                stack.push(Value::Str(s));
            }
            b'q' => {
                let k = r.u8()? as u32;
                let v = stack.last().ok_or("BINPUT on empty stack")?.clone();
                memo.insert(k, v);
            }
            b'r' => {
                let k = r.u32()?;
                let v = stack.last().ok_or("BINPUT on empty stack")?.clone();
                memo.insert(k, v);
            }
            b'h' | b'j' => {
                let k = if op == b'h' { r.u8()? as u32 } else { r.u32()? };
                stack.push(memo.get(&k).ok_or("BINGET of an unknown key")?.clone());
            }
            b'c' => {
                let module = r.line()?;
                let name = r.line()?;
                let g = match (module.as_str(), name.as_str()) {
                    ("torch._utils", "_rebuild_tensor_v2") => Global::RebuildTensor,
                    ("collections", "OrderedDict") => Global::OrderedDict,
                    ("torch", "FloatStorage") => Global::Storage(Dtype::F32),
                    ("torch", "LongStorage") => Global::Storage(Dtype::I64),
                    _ => return err(format!("refusing global {module}.{name}")),
                };
                stack.push(Value::Global(g));
            }
            0x85 => {
                let a = pop(&mut stack)?;
                stack.push(Value::Tuple(vec![a]));
            }
            0x86 => {
                let b = pop(&mut stack)?;
                let a = pop(&mut stack)?;
                stack.push(Value::Tuple(vec![a, b]));
            }
            0x87 => {
                let c = pop(&mut stack)?;
                let b = pop(&mut stack)?;
                let a = pop(&mut stack)?;
                stack.push(Value::Tuple(vec![a, b, c]));
            }
            b't' => {
                let items = pop_mark(&mut stack)?;
                stack.push(Value::Tuple(items));
            }
            b'Q' => {
                // Persistent id: ('storage', StorageType, key, location, numel).
                let Value::Tuple(t) = pop(&mut stack)? else {
                    return err("persistent id is not a tuple");
                };
                match t.as_slice() {
                    [
                        Value::Str(tag),
                        Value::Global(Global::Storage(dtype)),
                        Value::Str(key),
                        Value::Str(_),
                        Value::Int(_),
                    ] if tag == "storage" => stack.push(Value::Storage {
                        key: key.clone(),
                        dtype: *dtype,
                    }),
                    _ => return err("unexpected persistent id"),
                }
            }
            b'R' => {
                let args = pop(&mut stack)?;
                let f = pop(&mut stack)?;
                match (f, args) {
                    (Value::Global(Global::OrderedDict), Value::Tuple(a)) if a.is_empty() => {
                        stack.push(Value::Dict(Vec::new()));
                    }
                    (Value::Global(Global::RebuildTensor), Value::Tuple(a)) if a.len() >= 4 => {
                        let Value::Storage { key, dtype } = &a[0] else {
                            return err("tensor without a storage");
                        };
                        let shape = as_usizes(&a[2])?;
                        let stride = as_usizes(&a[3])?;
                        stack.push(Value::Tensor(Tensor {
                            key: key.clone(),
                            dtype: *dtype,
                            offset: as_usize(&a[1])?,
                            shape,
                            stride,
                        }));
                    }
                    _ => return err("refusing a call that is not a tensor or an OrderedDict"),
                }
            }
            b's' => {
                let v = pop(&mut stack)?;
                let k = pop(&mut stack)?;
                set_items(&mut stack, vec![k, v])?;
            }
            b'u' => {
                let items = pop_mark(&mut stack)?;
                set_items(&mut stack, items)?;
            }
            b'a' => {
                let v = pop(&mut stack)?;
                let Some(Value::List(l)) = stack.last_mut() else {
                    return err("APPEND on something that is not a list");
                };
                l.push(v);
            }
            b'e' => {
                let items = pop_mark(&mut stack)?;
                let Some(Value::List(l)) = stack.last_mut() else {
                    return err("APPENDS on something that is not a list");
                };
                l.extend(items);
            }
            b'b' => {
                // BUILD only carries `_metadata` for a state dict. Drop it, never call anything.
                let _state = pop(&mut stack)?;
                if !matches!(stack.last(), Some(Value::Dict(_))) {
                    return err("BUILD on something that is not a dict");
                }
            }
            other => return err(format!("refusing pickle opcode 0x{other:02x}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_global_that_could_run_code_is_refused() {
        // GLOBAL os.system, then a call: what a malicious checkpoint would contain.
        let evil = b"\x80\x02cos\nsystem\nX\x02\x00\x00\x00lsR.";
        let e = parse(evil).unwrap_err();
        assert!(e.contains("refusing global os.system"), "{e}");
    }

    #[test]
    fn an_unknown_opcode_is_refused() {
        // REDUCE-like object construction through INST is not on the list.
        assert!(parse(b"\x80\x02i").unwrap_err().contains("refusing"));
    }

    #[test]
    fn a_plain_dict_parses() {
        let v = parse(b"\x80\x02}X\x01\x00\x00\x00aK\x07s.").unwrap();
        let Value::Dict(d) = v else { panic!() };
        assert!(matches!(d[0].1, Value::Int(7)));
    }
}

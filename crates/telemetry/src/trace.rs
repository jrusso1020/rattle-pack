//! Explicit version 00 trace context. Callers own entropy and sampling policy.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Context {
    trace: String,
    span: String,
    sampled: bool,
}

fn hex(bytes: &[u8]) -> String {
    let digits = b"0123456789abcdef";
    let mut out = String::new();
    for byte in bytes {
        out.push(digits[(byte >> 4) as usize] as char);
        out.push(digits[(byte & 15) as usize] as char);
    }
    out
}

impl Context {
    /// Reject ambiguous, uppercase, wrong-size and all-zero identifiers.
    pub fn extract(values: &[&[u8]]) -> Option<Self> {
        if values.len() != 1 {
            return None;
        }
        let raw = values[0];
        if raw.len() != 55 || !raw.starts_with(b"00-") || raw[35] != b'-' || raw[52] != b'-' {
            return None;
        }
        for part in [&raw[3..35], &raw[36..52], &raw[53..]] {
            if !part
                .iter()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
            {
                return None;
            }
        }
        if raw[3..35].iter().all(|b| *b == b'0') || raw[36..52].iter().all(|b| *b == b'0') {
            return None;
        }
        Some(Self {
            trace: String::from_utf8(raw[3..35].to_vec()).ok()?,
            span: String::from_utf8(raw[36..52].to_vec()).ok()?,
            sampled: matches!(
                raw[54],
                b'1' | b'3' | b'5' | b'7' | b'9' | b'b' | b'd' | b'f'
            ),
        })
    }
    pub fn root(trace: [u8; 16], span: [u8; 8], sampled: bool) -> Option<Self> {
        if trace == [0; 16] || span == [0; 8] {
            return None;
        }
        Some(Self {
            trace: hex(&trace),
            span: hex(&span),
            sampled,
        })
    }
    pub fn child(&self, span: [u8; 8]) -> Option<Self> {
        let id = hex(&span);
        if span == [0; 8] || id == self.span {
            return None;
        }
        Some(Self {
            trace: self.trace.clone(),
            span: id,
            sampled: self.sampled,
        })
    }
    pub fn trace_id(&self) -> &str {
        &self.trace
    }
    pub fn span_id(&self) -> &str {
        &self.span
    }
    pub fn sampled(&self) -> bool {
        self.sampled
    }
    /// Return a traceparent header value. Clear unknown flag bits.
    pub fn inject(&self) -> String {
        let flags = if self.sampled { "01" } else { "00" };
        format!("00-{}-{}-{flags}", self.trace, self.span)
    }
}

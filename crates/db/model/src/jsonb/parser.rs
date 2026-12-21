use super::{put, Decimal, FieldCode, InvalidValue, Jsonb, TooLong, Value, DEPTH, LIMIT};

pub(super) fn parse(bytes: &[u8]) -> Result<Jsonb, FieldCode> {
    if bytes.len() > LIMIT {
        return Err(TooLong);
    }
    let mut parser = Parser {
        rest: bytes,
        number_budget: LIMIT,
    };
    let value = parser.value(0)?;
    parser.space();
    if !parser.rest.is_empty() {
        return Err(InvalidValue);
    }
    Jsonb::checked(value.0)
}

struct Parser<'a> {
    rest: &'a [u8],
    // A few bytes of exponent can otherwise expand into thousands of digits per element.
    number_budget: usize,
}

impl<'a> Parser<'a> {
    fn space(&mut self) {
        while matches!(self.rest.first(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.rest = &self.rest[1..];
        }
    }

    fn take(&mut self, token: &[u8]) -> bool {
        if let Some(tail) = self.rest.strip_prefix(token) {
            self.rest = tail;
            true
        } else {
            false
        }
    }

    fn next(&mut self) -> Result<u8, FieldCode> {
        let (&byte, tail) = self.rest.split_first().ok_or(InvalidValue)?;
        self.rest = tail;
        Ok(byte)
    }

    fn value(&mut self, depth: usize) -> Result<Jsonb, FieldCode> {
        self.space();
        if self.take(b"null") {
            return Ok(Jsonb::null());
        }
        if self.take(b"true") {
            return Ok(Jsonb::boolean(true));
        }
        if self.take(b"false") {
            return Ok(Jsonb::boolean(false));
        }
        match self.rest.first() {
            Some(b'"') => Ok(Jsonb(Value::String(self.string()?))),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(b'[' | b'{') if depth == DEPTH => Err(TooLong),
            Some(b'[') => {
                self.next()?;
                self.space();
                let mut items = Vec::new();
                if !self.take(b"]") {
                    loop {
                        items.push(self.value(depth + 1)?);
                        self.space();
                        if self.take(b"]") {
                            break;
                        }
                        if !self.take(b",") {
                            return Err(InvalidValue);
                        }
                    }
                }
                Ok(Jsonb(Value::Array(items)))
            }
            Some(b'{') => {
                self.next()?;
                self.space();
                let mut fields = Vec::new();
                if !self.take(b"}") {
                    loop {
                        self.space();
                        let key = self.string()?;
                        self.space();
                        if !self.take(b":") {
                            return Err(InvalidValue);
                        }
                        put(&mut fields, key, self.value(depth + 1)?);
                        self.space();
                        if self.take(b"}") {
                            break;
                        }
                        if !self.take(b",") {
                            return Err(InvalidValue);
                        }
                    }
                }
                Ok(Jsonb(Value::Object(fields)))
            }
            _ => Err(InvalidValue),
        }
    }

    fn string(&mut self) -> Result<String, FieldCode> {
        if !self.take(b"\"") {
            return Err(InvalidValue);
        }
        let mut bytes = Vec::new();
        loop {
            match self.next()? {
                b'"' => return String::from_utf8(bytes).map_err(|_| FieldCode::InvalidText),
                0..=31 => return Err(InvalidValue),
                b'\\' => match self.next()? {
                    ch @ (b'"' | b'\\' | b'/') => bytes.push(ch),
                    b'b' => bytes.push(8),
                    b'f' => bytes.push(12),
                    b'n' => bytes.push(b'\n'),
                    b'r' => bytes.push(b'\r'),
                    b't' => bytes.push(b'\t'),
                    b'u' => {
                        let mut buf = [0; 4];
                        bytes.extend_from_slice(self.unicode()?.encode_utf8(&mut buf).as_bytes());
                    }
                    _ => return Err(InvalidValue),
                },
                ch => bytes.push(ch),
            }
        }
    }

    fn hex_quad(&mut self) -> Result<u32, FieldCode> {
        let mut n = 0;
        for _ in 0..4 {
            n = n * 16 + u32::from(super::super::hex_digit(self.next()?).ok_or(InvalidValue)?);
        }
        Ok(n)
    }

    fn unicode(&mut self) -> Result<char, FieldCode> {
        let mut code = self.hex_quad()?;
        if code == 0 {
            return Err(InvalidValue);
        }
        if (0xd800..=0xdbff).contains(&code) {
            if !self.take(b"\\u") {
                return Err(InvalidValue);
            }
            let low = self.hex_quad()?;
            if !(0xdc00..=0xdfff).contains(&low) {
                return Err(InvalidValue);
            }
            code = 0x10000 + (code - 0xd800) * 1024 + low - 0xdc00;
        }
        char::from_u32(code).ok_or(InvalidValue)
    }

    fn digits(&mut self) -> Result<&'a str, FieldCode> {
        let n = self.rest.iter().take_while(|b| b.is_ascii_digit()).count();
        if n == 0 {
            return Err(InvalidValue);
        }
        let (digits, rest) = self.rest.split_at(n);
        self.rest = rest;
        std::str::from_utf8(digits).map_err(|_| InvalidValue)
    }

    fn number(&mut self) -> Result<Jsonb, FieldCode> {
        let negative = self.take(b"-");
        let whole = self.digits()?;
        if whole.len() > 1 && whole.starts_with('0') {
            return Err(InvalidValue);
        }
        let frac = if self.take(b".") { self.digits()? } else { "" };
        let mut shift = 0_i32;
        if self.take(b"e") || self.take(b"E") {
            let minus = self.take(b"-");
            if !minus {
                self.take(b"+");
            }
            for digit in self.digits()?.bytes() {
                shift = shift * 10 + i32::from(digit - b'0');
                if shift > 2 * LIMIT as i32 {
                    return Err(TooLong);
                }
            }
            if minus {
                shift = -shift;
            }
        }

        // Shift the decimal point over the significant digits, never through f64.
        let digits = format!("{whole}{frac}");
        let significant = digits.trim_start_matches('0');
        let point = whole.len() as i32 + shift - (digits.len() - significant.len()) as i32;
        let significant = significant.trim_end_matches('0');
        if significant.is_empty() {
            return Ok(Jsonb::integer(0));
        }
        let mut text = String::new();
        if negative {
            text.push('-');
        }
        if point <= 0 {
            text.push_str("0.");
            text.push_str(&"0".repeat((-point) as usize));
            text.push_str(significant);
        } else if point as usize >= significant.len() {
            text.push_str(significant);
            text.push_str(&"0".repeat(point as usize - significant.len()));
        } else {
            let (left, right) = significant.split_at(point as usize);
            text.push_str(left);
            text.push('.');
            text.push_str(right);
        }
        self.number_budget = self.number_budget.checked_sub(text.len()).ok_or(TooLong)?;
        Ok(Jsonb::number(
            Decimal::parse(text.as_bytes()).ok_or(InvalidValue)?,
        ))
    }
}

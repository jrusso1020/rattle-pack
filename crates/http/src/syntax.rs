use super::{verified, ParseError, Request};

pub(super) fn parse_head(head: &[u8], max_body: usize) -> Result<(Request, usize), ParseError> {
    let (line, mut fields) = take_line(head)?;
    let (method, target) = request_line(line)?;
    let mut host = false;
    let mut length = None;
    let mut close = false;

    loop {
        let (line, rest) = take_line(fields)?;
        fields = rest;
        if line.is_empty() {
            break;
        }
        let (name, value) = field(line)?;
        if name.eq_ignore_ascii_case(b"host") {
            if host || !valid_host(value) {
                return Err(ParseError::BadRequest);
            }
            host = true;
        } else if name.eq_ignore_ascii_case(b"content-length") {
            if length.is_some() {
                return Err(ParseError::BadRequest);
            }
            length = Some(value);
        } else if name.eq_ignore_ascii_case(b"transfer-encoding")
            || name.eq_ignore_ascii_case(b"upgrade")
        {
            return Err(ParseError::UnsupportedFraming);
        } else if name.eq_ignore_ascii_case(b"expect") {
            return Err(ParseError::UnsupportedExpectation);
        } else if name.eq_ignore_ascii_case(b"connection") {
            close |= connection_closes(value)?;
        }
    }
    if !host {
        return Err(ParseError::BadRequest);
    }
    let size = match length {
        Some(value) => decimal_length(value, max_body)?,
        None => 0,
    };
    let request = Request {
        method: method.to_vec(),
        target: target.to_vec(),
        body: Vec::new(),
        close,
    };
    Ok((request, size))
}

fn take_line(input: &[u8]) -> Result<(&[u8], &[u8]), ParseError> {
    let mut index = 0;
    while index < input.len() {
        if input[index] == b'\n' {
            if index == 0 || input[index - 1] != b'\r' {
                return Err(ParseError::BadRequest);
            }
            return Ok((&input[..index - 1], &input[index + 1..]));
        }
        index += 1;
    }
    Err(ParseError::BadRequest)
}

fn request_line(line: &[u8]) -> Result<(&[u8], &[u8]), ParseError> {
    let mut parts = line.split(|byte| *byte == b' ');
    let method = parts.next().ok_or(ParseError::BadRequest)?;
    let target = parts.next().ok_or(ParseError::BadRequest)?;
    let version = parts.next().ok_or(ParseError::BadRequest)?;
    if parts.next().is_some()
        || version != b"HTTP/1.1"
        || !is_token(method)
        || !valid_target(target)
    {
        return Err(ParseError::BadRequest);
    }
    if method == b"CONNECT" {
        return Err(ParseError::UnsupportedFraming);
    }
    Ok((method, target))
}

fn valid_target(target: &[u8]) -> bool {
    if target.is_empty() || target[0] != b'/' {
        return false;
    }
    let mut index = 0;
    while index < target.len() {
        let byte = target[index];
        if byte == b'%' {
            if target.len() - index < 3
                || !target[index + 1].is_ascii_hexdigit()
                || !target[index + 2].is_ascii_hexdigit()
            {
                return false;
            }
            index += 3;
        } else if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'.'
                    | b'_'
                    | b'~'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b':'
                    | b'@'
                    | b'/'
                    | b'?'
            )
        {
            index += 1;
        } else {
            return false;
        }
    }
    true
}

fn field(line: &[u8]) -> Result<(&[u8], &[u8]), ParseError> {
    let mut parts = line.splitn(2, |byte| *byte == b':');
    let name = parts.next().ok_or(ParseError::BadRequest)?;
    let value = parts.next().ok_or(ParseError::BadRequest)?;
    if !is_token(name) {
        return Err(ParseError::BadRequest);
    }
    let mut index = 0;
    while index < value.len() {
        let byte = value[index];
        if byte != b'\t' && !(b' '..=b'~').contains(&byte) {
            return Err(ParseError::BadRequest);
        }
        index += 1;
    }
    Ok((name, trim_ows(value)))
}

fn is_token(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.iter().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    *byte,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn trim_ows(value: &[u8]) -> &[u8] {
    let mut start = 0;
    let mut end = value.len();
    while start < end && matches!(value[start], b' ' | b'\t') {
        start += 1;
    }
    while start < end && matches!(value[end - 1], b' ' | b'\t') {
        end -= 1;
    }
    &value[start..end]
}

fn valid_host(value: &[u8]) -> bool {
    let mut parts = value.split(|byte| *byte == b':');
    let name = parts.next().unwrap_or(b"");
    if name.is_empty() {
        return false;
    }
    let labels = name.split(|byte| *byte == b'.');
    for label in labels {
        if label.is_empty()
            || !label[0].is_ascii_alphanumeric()
            || !label[label.len() - 1].is_ascii_alphanumeric()
            || !label
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
        {
            return false;
        }
    }
    if let Some(port) = parts.next() {
        match decimal_length(port, 65535) {
            Ok(number) if number > 0 => {}
            _ => return false,
        }
    }
    parts.next().is_none()
}

fn connection_closes(value: &[u8]) -> Result<bool, ParseError> {
    let mut close = false;
    for part in value.split(|byte| *byte == b',') {
        let token = trim_ows(part);
        if !is_token(token) {
            return Err(ParseError::BadRequest);
        }
        close |= token.eq_ignore_ascii_case(b"close");
    }
    Ok(close)
}

fn decimal_length(value: &[u8], cap: usize) -> Result<usize, ParseError> {
    if value.is_empty() || !value.iter().all(|byte| byte.is_ascii_digit()) {
        return Err(ParseError::BadRequest);
    }
    let mut length = 0;
    for byte in value {
        length =
            verified::length_digit(length, *byte - b'0', cap).ok_or(ParseError::BodyTooLarge)?;
    }
    Ok(length)
}

//! Explicit GET operations with bounded integer queries and JSON object responses.
use super::{decoded_query, Dispatcher, Handler, Param, QueryLimits, Response};
use pack_http::{Request, Status};

#[derive(Clone, Copy)]
pub struct Field {
    pub name: &'static str,
    pub min: u32,
    pub max: u32,
}

impl Field {
    fn accepts(&self, value: u32) -> bool {
        value >= self.min && value <= self.max
    }
}

#[derive(Clone, Copy)]
pub struct Parameter {
    pub field: Field,
    /// None means required. Defaults apply only when absent.
    pub default: Option<u32>,
}

/// A typed application adapter. Map validated values into the input type, run
/// once, then supply the named response properties. Adapter mismatches are 500.
pub trait Operation {
    type Input;
    type Output;
    fn input(values: &Values) -> Option<Self::Input>;
    fn run(input: Self::Input) -> Self::Output;
    fn output(result: Self::Output) -> Values;
}

pub struct Values(pub Vec<(&'static str, u32)>);

impl Values {
    pub fn get(&self, name: &str) -> Option<u32> {
        for (key, value) in &self.0 {
            if *key == name {
                return Some(*value);
            }
        }
        None
    }
}

fn invoke<T: Operation>(values: &Values) -> Option<Values> {
    let input = T::input(values)?;
    Some(T::output(T::run(input)))
}

pub struct Get {
    path: &'static str,
    query: Vec<Parameter>,
    response: Vec<Field>,
    call: fn(&Values) -> Option<Values>,
}

pub fn get<T: Operation + 'static>(
    path: &'static str,
    query: Vec<Parameter>,
    response: Vec<Field>,
) -> Get {
    Get {
        path,
        query,
        response,
        call: invoke::<T>,
    }
}

// A restricted alphabet keeps metadata literal in both JSON and the router.
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn valid(fields: &[Field]) -> bool {
    for (i, field) in fields.iter().enumerate() {
        if !identifier(field.name)
            || field.min > field.max
            || fields[..i].iter().any(|f| f.name == field.name)
        {
            return false;
        }
    }
    true
}

impl Get {
    fn valid(&self) -> bool {
        if self.path.len() > 96
            || !self.path.starts_with('/')
            || !self.path[1..].split('/').all(identifier)
            || self.query.len() > 8
            || self.response.is_empty()
            || self.response.len() > 8
            || !valid(&self.response)
        {
            return false;
        }
        let mut fields = Vec::new();
        for p in &self.query {
            if let Some(value) = p.default {
                if !p.field.accepts(value) {
                    return false;
                }
            }
            fields.push(p.field);
        }
        valid(&fields)
    }

    fn execute(&self, request: &Request) -> Result<Response, Status> {
        let limits = QueryLimits {
            max_raw: 1024,
            max_fields: 8,
            max_decoded: 512,
        };
        let query = decoded_query(request, limits).map_err(|_| Status::BadRequest)?;
        let invalid = Status::UnprocessableContent;
        let mut input = Values(Vec::new());
        for pair in query {
            let p = self
                .query
                .iter()
                .find(|p| p.field.name == pair.name)
                .ok_or(invalid)?;
            let raw = pair.value.ok_or(invalid)?;
            if input.get(p.field.name).is_some() || !raw.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid);
            }
            let value = raw.parse::<u32>().map_err(|_| invalid)?;
            if !p.field.accepts(value) {
                return Err(invalid);
            }
            input.0.push((p.field.name, value));
        }
        for p in &self.query {
            if input.get(p.field.name).is_none() {
                input.0.push((p.field.name, p.default.ok_or(invalid)?));
            }
        }

        let fault = Status::InternalServerError;
        let result = (self.call)(&input).ok_or(fault)?;
        if result.0.len() != self.response.len() {
            return Err(fault);
        }
        let mut body = String::from("{");
        for field in &self.response {
            let value = result.get(field.name).ok_or(fault)?;
            if !field.accepts(value) {
                return Err(fault);
            }
            if body.len() > 1 {
                body.push(',');
            }
            body.push_str(&format!(r#""{}":{}"#, field.name, value));
        }
        body.push('}');
        Ok(Response::json(Status::Ok, body.into_bytes()))
    }
}

// Only build can turn a declaration into a handler after checking its metadata.
pub struct CheckedGet(Get);

impl Handler<(), ()> for CheckedGet {
    fn handle(&self, request: &Request, _: &[Param], _: &mut ()) -> Result<Option<Response>, ()> {
        Ok(Some(match self.0.execute(request) {
            Ok(response) => response,
            Err(status) => Response::new(status, Vec::new()),
        }))
    }
}

fn integer(field: Field, default: Option<u32>) -> String {
    let mut schema = format!(
        r#"{{"type":"integer","minimum":{},"maximum":{}"#,
        field.min, field.max
    );
    if let Some(value) = default {
        schema.push_str(&format!(r#","default":{}"#, value));
    }
    schema.push('}');
    schema
}

fn describe(doc: &mut String, route: &Get) {
    doc.push_str(&format!(r#""{}":{{"get":{{"parameters":["#, route.path));
    for (i, p) in route.query.iter().enumerate() {
        if i > 0 {
            doc.push(',');
        }
        doc.push_str(&format!(
            r#"{{"name":"{}","in":"query","required":{},"schema":{}}}"#,
            p.field.name,
            p.default.is_none(),
            integer(p.field, p.default)
        ));
    }
    doc.push_str(r#"],"responses":{"200":{"description":"OK","content":{"application/json":{"schema":{"type":"object","additionalProperties":false,"properties":{"#);
    for (i, field) in route.response.iter().enumerate() {
        if i > 0 {
            doc.push(',');
        }
        doc.push_str(&format!(r#""{}":{}"#, field.name, integer(*field, None)));
    }
    doc.push_str(r#"},"required":["#);
    for (i, field) in route.response.iter().enumerate() {
        if i > 0 {
            doc.push(',');
        }
        doc.push_str(&format!(r#""{}""#, field.name));
    }
    doc.push_str(r#"]}}}},"400":{"description":"Malformed or over-budget query"},"422":{"description":"Invalid query parameter"},"500":{"description":"Invalid application response"}}}}"#);
}

/// Build the router and OpenAPI 3.1 document together. Reject the entire set on
/// invalid declarations, duplicate paths or more than 16 operations.
pub fn build(
    title: &str,
    version: &str,
    routes: Vec<Get>,
) -> Option<(Dispatcher<CheckedGet>, String)> {
    if !identifier(title)
        || version.len() > 48
        || !version.split('.').all(identifier)
        || routes.is_empty()
        || routes.len() > 16
    {
        return None;
    }
    let mut doc = format!(
        r#"{{"openapi":"3.1.0","info":{{"title":"{}","version":"{}"}},"paths":{{"#,
        title, version
    );
    let mut app = Dispatcher::http();
    let mut paths = Vec::new();
    for route in routes {
        let path = route.path;
        if !route.valid() || paths.contains(&path) {
            return None;
        }
        if !paths.is_empty() {
            doc.push(',');
        }
        paths.push(path);
        describe(&mut doc, &route);
        if !app.route(b"GET", path.as_bytes(), CheckedGet(route)) {
            return None;
        }
    }
    doc.push_str("}}");
    Some((app, doc))
}

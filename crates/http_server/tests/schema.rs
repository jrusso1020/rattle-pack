use pack_http::{RequestParser, Status};
use pack_http_server::schema::{build, get, Field, Get, Operation, Parameter, Values};
use pack_http_server::Handler;

struct Echo;
impl Operation for Echo {
    type Input = u32;
    type Output = u32;

    fn input(values: &Values) -> Option<u32> {
        values.get("n")
    }
    fn run(n: u32) -> u32 {
        n
    }
    fn output(n: u32) -> Values {
        Values(vec![("n", n)])
    }
}

const N: Field = Field {
    name: "n",
    min: 0,
    max: 9,
};
const PARAM: Parameter = Parameter {
    field: N,
    default: Some(0),
};

#[test]
fn reject_invalid_declarations_before_dispatch() {
    let route = || get::<Echo>("/echo", vec![PARAM], vec![N]);
    let fails = |routes: Vec<Get>| build("Test", "1", routes).is_none();
    assert!(fails(vec![route(), route()]));
    assert!(fails(vec![get::<Echo>(
        "/echo",
        vec![PARAM, PARAM],
        vec![N]
    )]));
    assert!(fails(vec![get::<Echo>(
        "/echo",
        vec![Parameter {
            default: Some(10),
            ..PARAM
        }],
        vec![N]
    )]));
    assert!(fails(vec![get::<Echo>(
        "/echo",
        vec![],
        vec![Field { name: "bad\"", ..N }]
    )]));
    assert!(fails(vec![get::<Echo>("/echo", vec![], vec![N, N])]));
    assert!(fails(vec![get::<Echo>("/:id", vec![], vec![N])]));
}

#[test]
fn invalid_output_is_never_serialized() {
    let route = |path, field| get::<Echo>(path, vec![PARAM], vec![field]);
    let (app, _) = build(
        "Test",
        "1",
        vec![
            route("/range", Field { min: 1, ..N }),
            route("/shape", Field { name: "other", ..N }),
        ],
    )
    .unwrap();
    for path in ["/range", "/shape"] {
        let wire = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n");
        let req = RequestParser::new(256, 0)
            .push(wire.as_bytes())
            .unwrap()
            .1
            .unwrap();
        let result = app.handle(&req, &[], &mut ()).unwrap().unwrap();
        assert_eq!(result.status, Status::InternalServerError);
        assert!(result.body.is_empty());
    }
}

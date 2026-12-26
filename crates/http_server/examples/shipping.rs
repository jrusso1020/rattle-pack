//! Print the same API's description with --openapi or serve one loopback connection.
use pack_http_server::schema::{build, get, Field, Get, Operation, Parameter, Values};
use pack_http_server::{LoopbackServer, ServerLimits, Shutdown};
use std::time::Duration;

struct Parcel {
    grams: u32,
    copies: u32,
}
struct Quote {
    cents: u32,
}
struct Shipping;

impl Operation for Shipping {
    type Input = Parcel;
    type Output = Quote;

    fn input(values: &Values) -> Option<Parcel> {
        Some(Parcel {
            grams: values.get("grams")?,
            copies: values.get("copies")?,
        })
    }

    fn run(parcel: Parcel) -> Quote {
        Quote {
            cents: (200 + parcel.grams / 10) * parcel.copies,
        }
    }

    fn output(quote: Quote) -> Values {
        Values(vec![("cents", quote.cents)])
    }
}

fn quote(path: &'static str, minimum: u32) -> Get {
    get::<Shipping>(
        path,
        vec![
            Parameter {
                field: Field {
                    name: "grams",
                    min: 1,
                    max: 5000,
                },
                default: None,
            },
            Parameter {
                field: Field {
                    name: "copies",
                    min: minimum,
                    max: 10,
                },
                default: Some(minimum),
            },
        ],
        vec![Field {
            name: "cents",
            min: 200 * minimum,
            max: 7000,
        }],
    )
}

fn main() {
    let (app, document) = build(
        "Shipping",
        "1.0",
        vec![quote("/quote", 1), quote("/bulk", 5)],
    )
    .unwrap();
    if std::env::args().nth(1).as_deref() == Some("--openapi") {
        println!("{}", document);
        return;
    }
    let limits = ServerLimits {
        max_connections: 1,
        ..ServerLimits::default()
    };
    let server = LoopbackServer::bind(0).unwrap();
    println!("Ready {}", server.local_addr().unwrap());
    server
        .serve_with_request_timeout(
            &app,
            &mut (),
            limits,
            &Shutdown::new(),
            Duration::from_secs(2),
        )
        .unwrap();
}

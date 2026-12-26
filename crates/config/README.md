# pack_config

Build an application-owned settings struct once, before starting workers. No
dependencies beyond std. Try the [consumer](examples/settings.rs) from the workspace.

```sh
DEMO_TOKEN=synthetic cargo run --offline -p pack_config --example settings
# workers=2 trace=false token=[REDACTED]
```

For a separate Cargo project beside this checkout, copy the example into
`src/main.rs` and add this dependency.

```toml
[dependencies]
pack_config = { path = "../rattle-pack/crates/config" }
```

## Contract

* Declare trusted uppercase ASCII keys (`[A-Z_][A-Z_0-9]*`) as public or secret.
  `load` looks up just these names using platform environment semantics.
  `parse` uses only the supplied text. Neither mutates the environment.
* Highest priority wins per key. Explicit `set` (last call wins), environment,
  named file, then typed default. No discovery. A specified file must be
  readable UTF-8 even when overridden. Unknown and duplicate file keys and
  malformed lines fail immediately. Use a small, trusted, dedicated file.
* Write one KEY=value per line (LF or CRLF). Blank lines and whole-line #
  comments are ignored. Spaces around keys are trimmed. Bytes after the first
  equals sign are literal, including spaces, quotes, # and further equals signs.
  No shell expansion, escapes, multiline values or inline comments.
* Call every accessor needed by your app at startup. Only the winning value
  is decoded. Blank input fails even with a default. `value` uses FromStr
  (bool accepts true/false), `None` requires a value. `bounded` checks both
  endpoints inclusively, including for defaults. Validate cross-field rules
  in your constructor. See [stock-service](../../examples/stock-service).
* Secret keys require `secret`. Only `expose()` returns plaintext. Config
  and Secret hide values in Debug. Library errors discard raw input, paths,
  unknown names and parser errors. Log only trusted schema names and safe
  errors. Public values, custom parsers, plaintext after exposure, storage,
  memory erasure and process inspection are outside this protection.

## Scope and design references

1. Select and validate typed settings. Follow [Pydantic Settings source
   priority](https://docs.pydantic.dev/latest/concepts/pydantic_settings/)
   and [envconfig required fields and defaults](https://github.com/kelseyhightower/envconfig).
2. Use an explicit file below the environment as in
   [dotenv](https://github.com/motdotla/dotenv#override), with the smaller
   literal grammar above. No global mutation or general dotenv compatibility.
3. Group settings per app as in [Rails custom configuration](https://guides.rubyonrails.org/configuring.html#custom-configuration).
   Exercise a real launch and a separate consumer. No global registry,
   profile system, hot reload or secret manager.

The Rattle contract in [verified.rt](src/verified.rt) addresses only the
access-mode decision. Native verification requires the pinned toolchain.
Cargo tests run the generated Rust projection. They exercise the call sites,
precedence, parsing and diagnostics without proving secrecy or I/O behavior.

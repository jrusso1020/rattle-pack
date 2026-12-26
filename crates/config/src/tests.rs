use super::*;
use Key::{Public, Secret as Private};

#[test]
fn winners_are_validated_without_falling_back() {
    let mut config =
        Config::parse(&[Public("N"), Public("FLAG")], "# settings\r\nN=7\r\n").unwrap();
    assert_eq!(config.bounded("N", Some(4), 1, 7), Ok(7));
    assert_eq!(config.value("FLAG", Some(false)), Ok(false));
    assert_eq!(
        config.bounded("FLAG", Some(0), 1, 2),
        Err(Error::OutOfRange("FLAG"))
    );
    config.set("N", "256".into()).unwrap();
    assert_eq!(config.value("N", Some(1u8)), Err(Error::Invalid("N")));
    config.set("N", "".into()).unwrap();
    assert_eq!(
        config.value("N", Some(String::new())),
        Err(Error::Invalid("N"))
    );
}

#[test]
fn diagnostics_exclude_untrusted_text() {
    let schema = [Public("N"), Private("TOKEN")];
    for (text, expected) in [
        ("synthetic", Error::InvalidLine(1)),
        ("synthetic=x", Error::UnknownLine(1)),
        ("TOKEN=x\n TOKEN =synthetic", Error::DuplicateLine(2)),
    ] {
        let error = Config::parse(&schema, text).unwrap_err();
        assert_eq!(error, expected);
        assert!(!format!("{error} {error:?}").contains("synthetic"));
    }
    let config = Config::parse(&schema, "TOKEN= synthetic=# \nN=synthetic").unwrap();
    let token = config.secret("TOKEN").unwrap();
    assert_eq!(config.secret("N").unwrap_err(), Error::WrongAccess("N"));
    assert_eq!(token.expose(), " synthetic=# ");
    assert_eq!(
        config.value::<String>("TOKEN", None),
        Err(Error::WrongAccess("TOKEN"))
    );
    let error = config.value::<u32>("N", None).unwrap_err();
    assert!(!format!("{config:#?} {token:?} {error} {error:?}").contains("synthetic"));
}

#[test]
fn schema_and_required_settings_fail_closed() {
    for keys in [vec![Public("1A")], vec![Public("A"), Private("A")]] {
        assert_eq!(Config::parse(&keys, "").unwrap_err(), Error::InvalidSchema);
    }
    let config = Config::parse(&[Private("KEY"), Public("A")], "").unwrap();
    assert_eq!(config.secret("KEY").unwrap_err(), Error::Missing("KEY"));
    assert_eq!(config.value::<bool>("A", None), Err(Error::Missing("A")));
    assert_eq!(config.value("TYPO", Some(true)), Err(Error::UnknownKey));
}

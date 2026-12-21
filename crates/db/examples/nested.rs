//! Run scripts/showcase nested on disposable PostgreSQL.
use pack_db::schema::{BigInt, Change, Column, Kind, Table, Text as SqlText};
use pack_db::{
    associations, cast, model, BuildError, ChildChange, ConstraintKind, Database, FieldCode,
    FieldError, Id, Migration, NestedChangeset, NestedError, NestedResult, NestedWriteError, Order,
    PageLimit, Postgres, PostgresSchema, Text, TransactionError, WithChildren, WriteError,
    WriteSession,
};

model! {
    pub struct Playlist("playlists") {
        pub id: Id,
        pub name: Text(32),
    }
}
model! {
    pub struct Track("tracks") {
        pub id: Id,
        pub playlist: Option<Id> => "playlist_id",
        pub title: Text(48),
    }
}
associations! { pub has_many Playlist::tracks(id) => Track::owner(playlist?); }

type Edit = NestedChangeset<Playlist, Track, Text, Text, Option<Id>>;
type Loaded = WithChildren<Playlist, Track>;

// Both forms have explicit writable fields. Only the association reads track IDs.
fn edit(
    current: Option<&Loaded>,
    name: &str,
    tracks: &[Vec<(&str, &str)>],
) -> Result<Edit, Vec<NestedError>> {
    let scope = Playlist::tracks()
        .unwrap()
        .nested(Track::id().unwrap(), PageLimit::new(8).unwrap())
        .unwrap()
        .allow_unlink()
        .allow_delete();
    let parent = cast!(Playlist { name }, &[("name", name)] => name);
    scope.cast(
        current,
        parent,
        tracks,
        |fields| cast!(Track { title }, fields => title),
    )
}

fn save<D: Database>(db: &D, changes: Edit) -> NestedResult<Playlist, Track, D::Error>
where
    D::Tx: WriteSession,
{
    changes.save(
        db,
        |write, name| write.set(Playlist::name()?, &name),
        |write, title| {
            write.set(Track::title()?, &title)?.constraint(
                ConstraintKind::Unique,
                Track::title()?,
                "playlist_title",
            )
        },
    )
}

fn load(db: &Postgres<'_>, id: Id) -> Result<Loaded, BuildError> {
    let mut playlists = Playlist::select(PageLimit::new(1).unwrap())?;
    playlists.eq(&Playlist::id()?, &id)?;
    let mut tracks = Track::select(PageLimit::new(8).unwrap())?;
    tracks.order_by(&Track::id()?, Order::Asc)?;
    Ok(db
        .all(playlists.preload(Playlist::tracks()?, tracks))
        .unwrap()
        .pop()
        .unwrap())
}

fn trim_queue(db: &Postgres<'_>) {
    let queue = save(
        db,
        edit(
            None,
            "Queue",
            &[
                vec![("title", "Keep")],
                vec![("title", "Archive")],
                vec![("title", "Discard")],
            ],
        )
        .unwrap(),
    )
    .unwrap();
    let archive = queue.children[1].id;
    let discard = queue.children[2].id;
    let unlink = archive.get().to_string();
    let delete = discard.get().to_string();
    let changes = edit(
        Some(&queue),
        "Short queue",
        &[
            vec![("id", &unlink), ("_remove", "unlink")],
            vec![("id", &delete), ("_remove", "delete")],
        ],
    )
    .unwrap();
    assert!(
        matches!(changes.children(),[ChildChange::Unlink(a),ChildChange::Delete(b)] if *a==archive && *b==discard)
    );
    let result = save(db, changes).unwrap();
    assert!(result.children.is_empty());
    let remaining = load(db, queue.record.id).unwrap();
    assert_eq!(remaining.children.len(), 1);
    assert_eq!(remaining.children[0].id, queue.children[0].id);
    println!("Kept the omitted track, unlinked Archive and deleted Discard.");
}

fn run(db: &Postgres<'_>) -> Result<(), BuildError> {
    let first = save(
        db,
        edit(
            None,
            "Night",
            &[vec![("title", "Moon")], vec![("title", "Stars")]],
        )
        .unwrap(),
    )
    .unwrap();
    let second = save(db, edit(None, "Day", &[vec![("title", "Sun")]]).unwrap()).unwrap();
    let night = load(db, first.record.id)?;
    let moon = night.children[0].id.get().to_string();
    let sun = second.children[0].id.get().to_string();
    let invalid = edit(
        Some(&night),
        "",
        &[vec![("title", "OK")], vec![("id", &sun), ("title", "")]],
    );
    assert!(matches!(
        invalid.err().unwrap().as_slice(),
        [
            NestedError::Parent(_),
            NestedError::Child {
                index: 1,
                error: FieldError {
                    field: "id",
                    code: FieldCode::InvalidId
                }
            },
            NestedError::Child {
                index: 1,
                error: FieldError { field: "title", .. }
            }
        ]
    ));
    println!(
        "Rejected a missing name, a track from another playlist and a blank title before saving."
    );

    let mixed = edit(
        Some(&night),
        "Evening",
        &[
            vec![("title", "Dusk")],
            vec![("id", &moon), ("title", "Crescent")],
        ],
    )
    .unwrap();
    let saved = save(db, mixed).unwrap();
    assert_eq!(saved.children[0].title.as_bytes(), b"Dusk");
    assert_eq!(saved.children[1].id, night.children[0].id);
    let evening = load(db, night.record.id)?;
    assert_eq!(evening.children.len(), 3);
    assert_eq!(evening.children[1].title.as_bytes(), b"Stars");
    println!("Renamed the playlist, inserted Dusk, edited Moon and retained the omitted Stars.");

    trim_queue(db);

    // The second insert conflicts with an omitted track in the same playlist.
    let duplicate = edit(
        Some(&evening),
        "Conflict",
        &[vec![("title", "Twilight")], vec![("title", "Stars")]],
    )
    .unwrap();
    assert!(matches!(
        save(db, duplicate),
        Err(TransactionError::Operation(NestedWriteError::Child {
            index: 1,
            error: WriteError::Field(FieldError {
                field: "title",
                code: FieldCode::Constraint(ConstraintKind::Unique)
            })
        }))
    ));
    println!("tracks[1].title failed its unique constraint. The rename and Twilight rolled back.");

    // Move a track in another transaction after casting. A stale edit must not follow it.
    let stale = edit(
        Some(&evening),
        "Stale",
        &[
            vec![("title", "Afterglow")],
            vec![("id", &moon), ("title", "Unexpected")],
        ],
    )
    .unwrap();
    let move_track = Track::update(Track::id()?, &evening.children[0].id)?
        .set(Track::playlist()?, &second.record.id)?;
    db.update(move_track).unwrap().unwrap();
    assert!(matches!(
        save(db, stale),
        Err(TransactionError::Operation(
            NestedWriteError::ChildMismatch { index: 1 }
        ))
    ));
    // Reuse the old page. Both operations on the moved track must fail,
    // restoring the two earlier removals and the parent name.
    let stars = evening.children[1].id.get().to_string();
    let dusk = evening.children[2].id.get().to_string();
    for action in ["delete", "unlink"] {
        let removals = edit(
            Some(&evening),
            "Stale removal",
            &[
                vec![("id", &stars), ("_remove", "unlink")],
                vec![("id", &dusk), ("_remove", "delete")],
                vec![("id", &moon), ("_remove", action)],
            ],
        )
        .unwrap();
        assert!(matches!(
            save(db, removals),
            Err(TransactionError::Operation(
                NestedWriteError::ChildMismatch { index: 2 }
            ))
        ));
    }
    println!("A moved target blocked deletion and unlinking. Both earlier removals rolled back.");
    let original = load(db, evening.record.id)?;
    assert_eq!(original.record.name.as_bytes(), b"Evening");
    assert_eq!(original.children.len(), 2);
    println!("A moved track stopped a stale update. The rename and Afterglow rolled back.");
    Ok(())
}

fn main() {
    let db = Postgres::new(5432, "pack", "postgres").unwrap();
    let playlists = Table::new("playlists")
        .add("id", Kind::Identity)
        .add("name", SqlText::new().printable(32));
    let tracks = Table::new("tracks")
        .add("id", Kind::Identity)
        .column(Column::new("playlist_id", BigInt::new().references("playlists", "id")).nullable())
        .add("title", SqlText::new().printable(48));
    let tables = Migration::schema(
        1,
        "playlists",
        PostgresSchema,
        &[Change::CreateTable(playlists), Change::CreateTable(tracks)],
    )
    .unwrap();
    let unique = Migration::schema(
        2,
        "unique_titles",
        PostgresSchema,
        &[Change::Index {
            name: "playlist_title",
            table: "tracks",
            columns: &["playlist_id", "title"],
            unique: true,
            predicate: None,
        }],
    )
    .unwrap();
    db.migrate(&[tables, unique]).unwrap();
    run(&db).unwrap();
}

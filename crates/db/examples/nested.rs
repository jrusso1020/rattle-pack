//! Run scripts/showcase nested on disposable PostgreSQL.
use pack_db::schema::{
    BigInt, Change, Column, Deferrable, ForeignKey, Kind, Table, Text as SqlText, Uuid as SqlUuid,
};
use pack_db::{
    associations, cast, model, BuildError, ChildChange, CompositeNestedChangeset, ConstraintKind,
    Database, FieldCode, FieldError, Id, Isolation, Migration, NestedCast, NestedChangeset,
    NestedError, NestedResult, NestedWriteError, Order, PageLimit, Postgres, PostgresSchema,
    Session, Text, TransactionError, TransactionIsolation, Uuid, WithChildren, WriteError,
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
fn edit(current: Option<&Loaded>, name: &str, tracks: &[Vec<(&str, &str)>]) -> NestedCast<Edit> {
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

model! {
    pub struct Album("albums") { pub id: Uuid, pub name: Text(32) }
}
model! {
    pub struct Credit("credits") {
        pub id: Uuid,
        pub album: Option<Uuid> => "album_id",
        pub role: Text(32),
    }
}
associations! { pub has_many Album::credits(id: Uuid) => Credit::owner(album?); }

type AlbumEdit = NestedChangeset<Album, Credit, Text, Text, Option<Uuid>, Uuid>;

fn album_edit(
    current: Option<&WithChildren<Album, Credit>>,
    name: &str,
    rows: &[Vec<(&str, &str)>],
) -> NestedCast<AlbumEdit> {
    let scope = Album::credits()
        .unwrap()
        .nested(Credit::id().unwrap(), PageLimit::new(8).unwrap())
        .unwrap()
        .allow_unlink();
    let parent = cast!(Album { name }, &[("name", name)] => name);
    scope.cast(
        current,
        parent,
        rows,
        |fields| cast!(Credit { role }, fields => role),
    )
}

fn save_album<D: Database>(db: &D, draft: AlbumEdit) -> NestedResult<Album, Credit, D::Error>
where
    D::Tx: WriteSession,
{
    draft.save(
        db,
        |write, name| write.set(Album::name()?, &name),
        |write, role| write.set(Credit::role()?, &role),
    )
}

fn albums(db: &Postgres<'_>) -> Result<(), BuildError> {
    let album = save_album(
        db,
        album_edit(
            None,
            "Demo",
            &[
                vec![("role", "Composer")],
                vec![("role", "Producer")],
                vec![("role", "Guest")],
            ],
        )
        .unwrap(),
    )
    .unwrap();
    let other = save_album(
        db,
        album_edit(None, "Live", &[vec![("role", "Drums")]]).unwrap(),
    )
    .unwrap();
    let stranger = other.children[0].id.to_string();
    let wrong = album_edit(
        Some(&album),
        "Wrong",
        &[vec![("id", &stranger), ("role", "Voice")]],
    );
    assert!(matches!(
        wrong.err().unwrap().as_slice(),
        [NestedError::Child {
            index: 0,
            error: FieldError {
                code: FieldCode::InvalidId,
                ..
            }
        }]
    ));

    let composer = album.children[0].id.to_string().to_uppercase();
    let guest = album.children[2].id.to_string();
    let published = album_edit(
        Some(&album),
        "Studio",
        &[
            vec![("id", &composer), ("role", "Arranger")],
            vec![("id", &guest), ("_remove", "unlink")],
        ],
    )
    .unwrap();
    let saved = save_album(db, published).unwrap();
    assert_eq!(saved.record.id, album.record.id);
    assert_eq!(saved.children.len(), 1);
    assert_eq!(saved.children[0].id, album.children[0].id);
    assert_eq!(saved.children[0].album, Some(album.record.id));

    // Force a late conflict with the omitted Producer credit.
    let conflict = album_edit(
        Some(&saved),
        "Discard",
        &[
            vec![("id", &composer), ("role", "Discard")],
            vec![("role", "Producer")],
        ],
    )
    .unwrap();
    assert!(
        matches!(save_album(db, conflict), Err(TransactionError::Operation(
        NestedWriteError::Child { index: 1, error: WriteError::Adapter(pack_db::postgres::Error::Constraint(v)) }
    )) if v.kind == pack_db::postgres::Constraint::Unique)
    );
    println!(
        "UUID album and credit edits preserved identity. A duplicate role rolled back both edits."
    );
    Ok(())
}

model! {
    pub struct SetList("set_lists") {
        pub org: Id, pub number: Id, pub name: Text(32),
    }
    keys { pub identity(org, number); }
}
model! {
    pub struct Song("songs") {
        pub id: Id,
        pub org: Id => "org_id",
        pub list: Option<Id> => "list_number",
        pub title: Text(32),
    }
}
model! {
    pub struct Poster("posters") {
        pub id: Id, pub org: Option<Id>, pub list: Option<Id>,
    }
}
associations! {
    pub has_many SetList::songs(org, number) => Song::owner(org, list?);
    pub has_many SetList::posters(org, number) => Poster::owner(org?, list?);
}

fn set_lists_migration() -> Migration {
    let lists = Table::new("set_lists")
        .add("org", BigInt::new().positive())
        .add("number", BigInt::new().positive())
        .add("name", SqlText::new().printable(32))
        .primary_key(&["org", "number"]);
    let songs = Table::new("songs")
        .add("id", Kind::Identity)
        .add("org_id", BigInt::new().positive())
        .column(Column::new("list_number", BigInt::new().positive()).nullable())
        .add("title", SqlText::new().printable(32));
    let posters = Table::new("posters")
        .add("id", Kind::Identity)
        .column(Column::new("org", BigInt::new().positive()).nullable())
        .column(Column::new("list", BigInt::new().positive()).nullable());
    Migration::schema(
        4,
        "set_lists",
        PostgresSchema,
        &[
            Change::CreateTable(lists),
            Change::CreateTable(songs),
            Change::CreateTable(posters),
            Change::AddForeignKey(
                ForeignKey::new(
                    "song_owner",
                    "songs",
                    "set_lists",
                    &[("org_id", "org"), ("list_number", "number")],
                )
                .deferrable(Deferrable::InitiallyDeferred),
            ),
        ],
    )
    .unwrap()
}

fn install_set_lists(db: &Postgres<'_>, initial: [Migration; 3]) -> Result<(), BuildError> {
    use pack_db::migration::MigrationError;
    use pack_db::postgres::{Constraint, Error};
    let mut changes = Vec::from(initial);
    changes.push(set_lists_migration());
    let owner = ForeignKey::new(
        "poster_owner",
        "posters",
        "set_lists",
        &[("org", "org"), ("list", "number")],
    );
    changes.push(
        Migration::schema(
            5,
            "protect_posters",
            PostgresSchema,
            &[Change::AddForeignKey(owner.match_full().not_valid())],
        )
        .unwrap(),
    );
    changes.push(
        Migration::schema(
            6,
            "validate_posters",
            PostgresSchema,
            &[Change::ValidateConstraint("posters", "poster_owner")],
        )
        .unwrap(),
    );

    // One old poster has only half a key. Stop at each target to commit
    // protection for new writes before scanning the old rows.
    db.migrate_to(&changes, 4).unwrap();
    let partial = || Poster::insert()?.set(Poster::org()?, &Id::new(1).unwrap());
    let legacy = db.insert(partial()?).unwrap().unwrap();
    db.migrate_to(&changes, 5).unwrap();
    assert!(matches!(db.insert(partial()?),
        Err(TransactionError::Operation(WriteError::Adapter(Error::Constraint(v))))
        if v.kind == Constraint::ForeignKey && v.matches("public", "posters", "poster_owner")));
    assert!(matches!(db.migrate(&changes),
        Err(TransactionError::Operation(MigrationError::Install {
            version: 6, source: Error::Constraint(v),
        })) if v.kind == Constraint::ForeignKey));
    assert_eq!(db.migration_status(&changes).unwrap().current(), 5);

    // No list was recorded. Retain the poster as unassigned.
    let repair = Poster::update(Poster::id()?, &legacy.id)?.set_null(Poster::org()?)?;
    let saved = db.update(repair).unwrap().unwrap();
    assert_eq!(saved.id, legacy.id);
    assert!(saved.org.is_none() && saved.list.is_none());
    assert_eq!(db.migrate(&changes).unwrap().current(), 6);
    assert!(db.migrate(&changes).unwrap().applied().is_empty());
    changes.push(takes_migration());
    assert_eq!(db.migrate(&changes).unwrap().current(), 7);
    changes.push(recordings_migration());
    assert_eq!(db.migrate(&changes).unwrap().current(), 8);
    println!("Blocked new partial keys, repaired the original poster and validated its link.");
    Ok(())
}

type SetEdit = CompositeNestedChangeset<SetList, Song, Text, Text, Id, Option<Id>>;

fn set_edit(
    owner: (Id, Id),
    current: Option<&WithChildren<SetList, Song>>,
    name: &str,
    rows: &[Vec<(&str, &str)>],
) -> SetEdit {
    let scope = SetList::songs()
        .unwrap()
        .nested(owner, Song::id().unwrap(), PageLimit::new(8).unwrap())
        .unwrap()
        .allow_unlink()
        .allow_delete();
    let parent = cast!(SetList { name }, &[("name",name)] => name);
    scope
        .cast(
            current,
            parent,
            rows,
            |fields| cast!(Song { title }, fields => title),
        )
        .unwrap()
}

fn save_set<D: Database>(db: &D, draft: SetEdit) -> NestedResult<SetList, Song, D::Error>
where
    D::Tx: WriteSession,
{
    draft.save(
        db,
        |write, name| write.set(SetList::name()?, &name),
        |write, title| write.set(Song::title()?, &title),
    )
}

fn set_lists(db: &Postgres<'_>) -> Result<(), BuildError> {
    let one = Id::new(1).unwrap();
    let two = Id::new(2).unwrap();
    let key = (one, one);
    let first = save_set(
        db,
        set_edit(
            key,
            None,
            "First",
            &[
                vec![("title", "Sky")],
                vec![("title", "Cloud")],
                vec![("title", "Rain")],
            ],
        ),
    )
    .unwrap();
    save_set(db, set_edit((two, one), None, "Second", &[])).unwrap();
    let sky = first.children[0].id.get().to_string();
    let cloud = first.children[1].id.get().to_string();
    let rain = first.children[2].id.get().to_string();
    let edited = save_set(
        db,
        set_edit(
            key,
            Some(&first),
            "Rehearsal",
            &[
                vec![("id", &sky), ("title", "Night")],
                vec![("id", &cloud), ("_remove", "unlink")],
                vec![("id", &rain), ("_remove", "delete")],
                vec![("title", "Stars")],
            ],
        ),
    )
    .unwrap();

    // A concurrent move changes only the organization. The local number still matches.
    let moved = edited.children[1].id;
    let change = Song::update(Song::id()?, &moved)?.set(Song::org()?, &two)?;
    assert_eq!(db.update(change).unwrap().unwrap().org, two);
    let stars = moved.get().to_string();
    let stale = set_edit(
        key,
        Some(&edited),
        "Stale",
        &[
            vec![("id", &sky), ("_remove", "delete")],
            vec![("id", &stars), ("_remove", "unlink")],
        ],
    );
    assert!(matches!(
        save_set(db, stale),
        Err(TransactionError::Operation(
            NestedWriteError::ChildMismatch { index: 1 }
        ))
    ));

    let page = PageLimit::new(8).unwrap();
    let mut songs = Song::select(page)?;
    songs.order_by(&Song::id()?, Order::Asc)?;
    let rows = db
        .all(songs.preload(Song::owner()?, SetList::select(page)?))
        .unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        rows[0].parent.as_ref().unwrap().name.as_bytes(),
        b"Rehearsal"
    );
    assert_eq!(rows[1].record.org, one);
    assert!(rows[1].parent.is_none());
    assert_eq!(rows[2].parent.as_ref().unwrap().org, two);
    let mut missing = Song::select(page)?;
    missing.filter(Song::owner()?.missing()?)?;
    assert_eq!(
        db.optional(missing).unwrap().unwrap().title.as_bytes(),
        b"Cloud"
    );

    // The UPDATE returns a row, but the missing list rejects the commit.
    let missing_list =
        Song::update(Song::id()?, &rows[0].record.id)?.set(Song::list()?, &Id::new(99).unwrap())?;
    assert!(matches!(db.update(missing_list),
        Err(TransactionError::Commit(pack_db::postgres::Error::Constraint(v)))
        if v.kind == pack_db::postgres::Constraint::ForeignKey && v.matches("public", "songs", "song_owner")));
    println!("A deferred foreign key rejected the move at commit.");

    // The same unlink operation clears both columns of a MATCH FULL link.
    let poster = db
        .insert(SetList::posters()?.insert(&edited.record)?)
        .unwrap()
        .unwrap();
    let poster_id = poster.id.get().to_string();
    let current = WithChildren {
        record: edited.record,
        children: vec![poster],
    };
    let draft = SetList::posters()?
        .nested(key, Poster::id()?, page)?
        .allow_unlink()
        .cast(
            Some(&current),
            Ok(()),
            &[vec![("id", poster_id.as_str()), ("_remove", "unlink")]],
            |_| Ok(()),
        )
        .unwrap();
    draft
        .save(
            db,
            |write, _| write.set(SetList::name()?, &current.record.name),
            |write, _| Ok(write),
        )
        .unwrap();
    let joined = Poster::select(page)?.left_join(Poster::owner()?)?;
    let rows = db.all(joined).unwrap();
    assert_eq!(rows.len(), 2);
    for (poster, owner) in rows {
        assert!(owner.is_none());
        assert!(Poster::owner()?.select(&poster)?.is_none());
    }
    println!("Unlink kept the organization on a song, cleared both poster keys and rejected a stale move.");
    Ok(())
}

// A take number is local to a set list. Cue numbers start at one for every take.
model! {
    pub struct Take("takes") {
        pub org: Id, pub list: Id, pub number: Id, pub name: Text(32),
    }
    keys { pub identity(org, list, number); }
}
model! {
    pub struct Cue("cues") {
        pub org: Id, pub list: Id, pub take: Id => "take_no",
        pub number: Id, pub label: Text(32),
    }
    keys { pub identity(org, list, take, number); }
}
associations! {
    pub has_many Take::cues(org, list, number) => Cue::performance(org, list, take);
}

fn takes_migration() -> Migration {
    let takes = Table::new("takes")
        .add("org", BigInt::new().positive())
        .add("list", BigInt::new().positive())
        .add("number", BigInt::new().positive())
        .primary_key(&["org", "list", "number"]);
    let cues = Table::new("cues")
        .add("org", BigInt::new().positive())
        .add("list", BigInt::new().positive())
        .add("take_no", BigInt::new().positive())
        .add("number", BigInt::new().positive())
        .add("label", SqlText::new().printable(32))
        .primary_key(&["org", "list", "take_no", "number"]);
    Migration::schema(
        7,
        "takes",
        PostgresSchema,
        &[
            Change::CreateTable(takes),
            Change::CreateTable(cues),
            Change::AddForeignKey(ForeignKey::new(
                "take_list",
                "takes",
                "set_lists",
                &[("org", "org"), ("list", "number")],
            )),
            Change::AddForeignKey(ForeignKey::new(
                "cue_take",
                "cues",
                "takes",
                &[("org", "org"), ("list", "list"), ("take_no", "number")],
            )),
        ],
    )
    .unwrap()
}

fn cues(db: &Postgres<'_>) -> Result<(), BuildError> {
    let one = Id::new(1).unwrap();
    let two = Id::new(2).unwrap();
    let cues = Take::cues()?;
    let identity = Cue::identity()?;
    let label = Text::parse(b"Start", 32).unwrap();
    for key in [(one, one, one), (one, one, two), (two, one, one)] {
        let take = db.insert(Take::identity()?.insert(key)?).unwrap().unwrap();
        let insert = cues
            .insert_with_key(&take, &identity, one)?
            .set(Cue::label()?, &label)?;
        db.insert(insert).unwrap().unwrap();
    }

    // Both the organization and take exist, but never in this combination.
    let missing = (two, one, two);
    let rename = |key| {
        cues.update_by_key(key, Cue::number()?, &one)?
            .set(Cue::label()?, &Text::parse(b"Lights", 32).unwrap())
    };
    assert!(db.update(rename(missing)?).unwrap().is_none());
    assert!(db
        .delete(cues.delete_by_key(missing, Cue::number()?, &one)?)
        .unwrap()
        .is_none());
    let changed = db.update(rename((one, one, two))?).unwrap().unwrap();
    let owner = db
        .optional(Cue::performance()?.select(&changed)?)
        .unwrap()
        .unwrap();
    assert_eq!(Take::identity()?.value(&owner)?, (one, one, two));

    let page = PageLimit::new(3).unwrap();
    let single = PageLimit::new(1).unwrap();
    let children = Cue::select(single)?.preload(Cue::performance()?, Take::select(single)?);
    let tree = Take::select(page)?.preload_per_parent(
        Take::cues()?,
        children,
        Cue::number()?,
        Order::Asc,
    )?;
    let rows = db.all(tree).unwrap();
    assert_eq!(rows.len(), 3);
    for row in rows {
        assert_eq!(row.children.len(), 1);
        let key = Take::identity()?;
        assert_eq!(key.value(&row.record)?, key.value(&row.children[0].parent)?);
    }

    let mut pages = Take::select(page)?.join_per_parent(
        Take::cues()?,
        Cue::select(single)?,
        Cue::number()?,
        Order::Asc,
    )?;
    pages.after((one, one, one), one)?;
    let groups = db.all(pages).unwrap();
    assert_eq!(groups.len(), 3);
    assert!(groups[0].children.is_empty());
    assert_eq!(groups[1].children[0].label.as_bytes(), b"Lights");
    assert_eq!(groups[2].children[0].label.as_bytes(), b"Start");
    println!("Edited the second take and resumed only the first take in the first organization.");
    Ok(())
}

// Unlink a recording from its take without changing its organization.
model! {
    pub struct Recording("recordings") {
        pub id: Id, pub org: Id, pub list: Option<Id>, pub take: Option<Id> => "take_no",
        pub title: Text(32),
    }
}
associations! {
    pub has_many Take::recordings(org, list, number) => Recording::performance(org, list?, take?);
}

fn recordings_migration() -> Migration {
    let recordings = Table::new("recordings")
        .add("id", Kind::Identity)
        .add("org", BigInt::new().positive())
        .column(Column::new("list", BigInt::new().positive()).nullable())
        .column(Column::new("take_no", BigInt::new().positive()).nullable())
        .add("title", SqlText::new().printable(32));
    let name = SqlText::new().printable(32).default_value("Untitled");
    // MATCH FULL would require clearing the organization too.
    let complete = "ALTER TABLE public.recordings ADD CONSTRAINT complete_take
        CHECK ((list IS NULL) = (take_no IS NULL))";
    Migration::schema(
        8,
        "recordings",
        PostgresSchema,
        &[
            Change::AddColumn("takes", Column::new("name", name)),
            Change::CreateTable(recordings),
            Change::AddForeignKey(ForeignKey::new(
                "recording_take",
                "recordings",
                "takes",
                &[("org", "org"), ("list", "list"), ("take_no", "number")],
            )),
            Change::Sql(complete),
        ],
    )
    .unwrap()
}

fn save_recordings<D: Database>(
    db: &D,
    key: (Id, Id, Id),
    current: Option<&WithChildren<Take, Recording>>,
    name: &str,
    rows: &[Vec<(&str, &str)>],
) -> NestedResult<Take, Recording, D::Error>
where
    D::Tx: WriteSession,
{
    Take::recordings()
        .unwrap()
        .nested(key, Recording::id().unwrap(), PageLimit::new(4).unwrap())
        .unwrap()
        .allow_unlink()
        .cast(
            current,
            cast!(Take { name }, &[("name", name)] => name),
            rows,
            |fields| cast!(Recording { title }, fields => title),
        )
        .unwrap()
        .save(
            db,
            |write, name| write.set(Take::name()?, &name),
            |write, title| write.set(Recording::title()?, &title),
        )
}

fn recordings(db: &Postgres<'_>) -> Result<(), BuildError> {
    let one = Id::new(1).unwrap();
    let key = (one, one, Id::new(3).unwrap());
    let first = save_recordings(
        db,
        key,
        None,
        "Session",
        &[
            vec![("title", "Guide")],
            vec![("title", "Vocal")],
            vec![("title", "Drums")],
        ],
    )
    .unwrap();
    let guide = first.children[0].id.get().to_string();
    let vocal = first.children[1].id.get().to_string();
    let drums = first.children[2].id.get().to_string();
    let edited = save_recordings(
        db,
        key,
        Some(&first),
        "Mix",
        &[
            vec![("id", &guide), ("_remove", "unlink")],
            vec![("id", &vocal), ("title", "Lead")],
        ],
    )
    .unwrap();
    assert_eq!(edited.children.len(), 1);
    let page = PageLimit::new(4).unwrap();
    let mut free = Recording::select(page)?;
    free.filter(Recording::performance()?.missing()?)?;
    let detached = db.optional(free).unwrap().unwrap();
    assert_eq!(detached.org, one);
    assert!(Recording::performance()?.select(&detached)?.is_none());

    // Move only the last component after preloading. The stale unlink must
    // roll back the earlier title change and the parent rename.
    let query = Take::identity()?
        .select(key)?
        .preload(Take::recordings()?, Recording::select(page)?);
    let snapshot = db
        .transaction_at(Isolation::RepeatableRead, |tx| tx.optional(query))
        .unwrap()
        .expect("expected exactly one take");
    let moved = Recording::update(Recording::id()?, &first.children[2].id)?
        .set(Recording::take()?, &one)?;
    db.update(moved).unwrap().unwrap();
    let stale = save_recordings(
        db,
        key,
        Some(&snapshot),
        "Stale",
        &[
            vec![("id", &vocal), ("title", "Discard")],
            vec![("id", &drums), ("_remove", "unlink")],
        ],
    );
    assert!(matches!(
        stale,
        Err(TransactionError::Operation(
            NestedWriteError::ChildMismatch { index: 1 }
        ))
    ));
    println!(
        "Unlinked the guide inside its organization. Moving the drums prevented a stale save."
    );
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
    let album = Table::new("albums")
        .add("id", SqlUuid::new().generated())
        .add("name", SqlText::new().printable(32))
        .primary_key(&["id"]);
    let credits = Table::new("credits")
        .add("id", SqlUuid::new().generated())
        .column(Column::new("album_id", SqlUuid::new().references("albums", "id")).nullable())
        .add("role", SqlText::new().printable(32))
        .primary_key(&["id"]);
    let credits_migration = Migration::schema(
        3,
        "album_credits",
        PostgresSchema,
        &[
            Change::CreateTable(album),
            Change::CreateTable(credits),
            Change::Index {
                name: "album_role",
                table: "credits",
                columns: &["album_id", "role"],
                unique: true,
                predicate: None,
            },
        ],
    )
    .unwrap();
    install_set_lists(&db, [tables, unique, credits_migration]).unwrap();
    set_lists(&db).unwrap();
    cues(&db).unwrap();
    recordings(&db).unwrap();
    albums(&db).unwrap();
    run(&db).unwrap();
}

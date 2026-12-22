//! Finds endgame tables on disk and reads from them.

use carbyne_alloc::{AllocError, Arena};
use rage_core::Text;
use rage_tb::{Contents, Files, MAX_MEN, Material, Table, Tables};

use crate::RandomFile;

const MAX_FOLDERS: usize = 16;
/// More tables than exist with seven men.
const MAX_TABLES: usize = 2048;
/// Files beyond this many are opened for each read. Processes may often have only 1024.
const MAX_OPEN: usize = 800;
/// No table needs more than this before its index, by a wide margin.
const HEAD: usize = 128 << 10;
const SYMBOLS: usize = 1 << 15;

/// Where a table is.
#[derive(Debug, Clone, Copy)]
struct Place {
    material: Material,
    folder: u8,
    file: Option<RandomFile>,
}

/// The files behind a set of tables.
#[derive(Debug, Clone, Copy)]
pub struct Disk<'a> {
    folders: [&'a [u8]; MAX_FOLDERS],
    results: &'a [Place],
    distances: &'a [Place],
}

fn path_of(folder: &[u8], material: Material, contents: Contents) -> Text<1024> {
    let mut path = Text::new();
    let name = material.name();
    let parts = [folder, b"/", name.as_bytes(), contents.suffix().as_bytes()];
    for byte in parts.into_iter().flatten() {
        path.push(*byte);
    }
    path
}

impl Disk<'_> {
    /// Closes all files.
    pub fn close(&self) {
        for place in self.results.iter().chain(self.distances) {
            if let Some(file) = place.file {
                file.close();
            }
        }
    }
}

impl Files for Disk<'_> {
    fn read(&self, table: usize, contents: Contents, offset: u64, to: &mut [u8]) -> bool {
        let places = match contents {
            Contents::Results => self.results,
            Contents::Distances => self.distances,
        };
        let Some(place) = places.get(table) else {
            return false;
        };
        if let Some(file) = place.file {
            return file.read(offset, to);
        }
        let folder = self.folders.get(usize::from(place.folder));
        let path = path_of(
            folder.copied().unwrap_or_default(),
            place.material,
            contents,
        );
        let Some(file) = RandomFile::open(path.as_bytes()) else {
            return false;
        };
        let good = file.read(offset, to);
        file.close();
        good
    }
}

/// The memory that tables need: one arena for lists and one for what the lists point to.
#[derive(Debug)]
pub struct Shelf<'s, 'a> {
    pub lists: &'s mut Arena<'a>,
    pub heads: &'s mut Arena<'a>,
}

/// Finds all tables in some folders, whose names are separated by colons.
pub fn load_tables<'a>(
    folders: &'a [u8],
    shelf: &mut Shelf<'_, 'a>,
) -> Result<Tables<'a, Disk<'a>>, AllocError> {
    let mut names: [&[u8]; MAX_FOLDERS] = [b""; MAX_FOLDERS];
    let given = folders.split(|b| *b == b':').filter(|f| !f.is_empty());
    for (name, folder) in names.iter_mut().zip(given) {
        *name = folder;
    }
    let mut open = 0;
    let (result_places, results) = load(&names, Contents::Results, shelf, &mut open)?;
    // Distances are needed at the root only, so their files need not stay open.
    let mut none = MAX_OPEN;
    let (distance_places, distances) = load(&names, Contents::Distances, shelf, &mut none)?;
    let men = results
        .iter()
        .filter_map(|(_, t)| Some(t.as_ref()?.material().men()))
        .max();
    Ok(Tables {
        files: Disk {
            folders: names,
            results: result_places,
            distances: distance_places,
        },
        results,
        distances,
        men: men.unwrap_or(0),
    })
}

type Listed<'a> = (&'a [Place], &'a [(u64, Option<Table<'a>>)]);

/// Reads the heads of all files of one sort.
fn load<'a>(
    folders: &[&'a [u8]; MAX_FOLDERS],
    contents: Contents,
    shelf: &mut Shelf<'_, 'a>,
    open: &mut usize,
) -> Result<Listed<'a>, AllocError> {
    let Shelf { lists, heads } = shelf;
    let mut found = [const { None::<(Material, u8)> }; MAX_TABLES];
    let mut count = 0;
    for material in Material::all(MAX_MEN) {
        let folder = folders.iter().position(|folder| {
            !folder.is_empty()
                && RandomFile::open(path_of(folder, material, contents).as_bytes())
                    .map(RandomFile::close)
                    .is_some()
        });
        if let (Some(folder), Some(slot)) = (folder, found.get_mut(count)) {
            *slot = Some((material, u8::try_from(folder).unwrap_or(0)));
            count += 1;
        }
    }
    let found = found.get_mut(..count).unwrap_or_default();
    found.sort_unstable_by_key(|f| f.map(|(material, _)| material.key()));

    let mut each = found.iter().flatten();
    let places = lists.alloc_with(count, |_| {
        let (material, folder) = each.next().copied().unwrap_or((Material::NONE, 0));
        let mut place = Place {
            material,
            folder,
            file: None,
        };
        if *open < MAX_OPEN {
            place.file = open_place(folders, &place, contents);
            *open += 1;
        }
        place
    })?;
    let places = &*places;
    let mut each = places.iter();
    let tables = lists.alloc_with(count, |_| {
        let Some(place) = each.next() else {
            return (0, None);
        };
        let table = match place.file {
            Some(file) => read_head(file, place.material, contents, heads),
            None => open_place(folders, place, contents).and_then(|file| {
                let table = read_head(file, place.material, contents, heads);
                file.close();
                table
            }),
        };
        (place.material.key(), table)
    })?;
    Ok((places, tables))
}

fn open_place(
    folders: &[&[u8]; MAX_FOLDERS],
    place: &Place,
    contents: Contents,
) -> Option<RandomFile> {
    let folder = folders.get(usize::from(place.folder))?;
    RandomFile::open(path_of(folder, place.material, contents).as_bytes())
}

/// Reads what has to stay in memory of a table.
fn read_head<'a>(
    file: RandomFile,
    material: Material,
    contents: Contents,
    heads: &mut Arena<'a>,
) -> Option<Table<'a>> {
    let bytes = file.bytes()?;
    let mut scratch = [0_u8; HEAD];
    let mut lengths = [0_u8; SYMBOLS];
    let head = scratch.get_mut(..usize::try_from(bytes).ok()?.min(HEAD))?;
    if !file.read(0, head) {
        return None;
    }
    // The first look only finds out how much is needed.
    let first = Table::parse(contents, material, head, &mut lengths, bytes)?;
    let (needed, symbols) = (first.head_bytes(), first.symbols());
    let mut bytes_of_head = head.get(..needed)?.iter();
    let head = heads.alloc_with(needed, |_| bytes_of_head.next().copied().unwrap_or(0));
    let head = head.ok()?;
    let lengths = heads.alloc_zeroed::<u8>(symbols).ok()?;
    Table::parse(contents, material, head, lengths, bytes)
}

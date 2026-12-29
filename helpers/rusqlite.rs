//! SQLite for Blood, over the `rusqlite` crate. Yours to edit.
use ::rusqlite::{params_from_iter, types::ValueRef, Connection, Error};

pub struct Db(std::sync::Mutex<Connection>);

impl Db {
    /// Opens a file, and creates it if needed. `:memory:` is a database that lives as long as this.
    pub fn open(path: &str) -> Result<Db, Error> { Connection::open(path).map(|c| Db(c.into())) }
    /// Runs one statement with `?1`, `?2` .. filled in, and returns how many rows it changed.
    pub fn execute(&self, sql: &str, values: &[Option<String>]) -> Result<usize, Error> {
        self.0.lock().unwrap().execute(sql, params_from_iter(values))
    }
    /// Runs many statements, separated by `;`.
    pub fn run(&self, sql: &str) -> Result<(), Error> { self.0.lock().unwrap().execute_batch(sql) }
    /// The rows, each value as text (`.None` is NULL).
    pub fn query(&self, sql: &str, values: &[Option<String>]) -> Result<Vec<Vec<Option<String>>>, Error> {
        let c = self.0.lock().unwrap();
        let mut s = c.prepare(sql)?;
        let n = s.column_count();
        let mut rows = s.query(params_from_iter(values))?;
        let mut out = vec![];
        while let Some(r) = rows.next()? {
            out.push((0..n).map(|i| Ok(match r.get_ref(i)? {
                ValueRef::Null => None,
                ValueRef::Integer(x) => Some(x.to_string()),
                ValueRef::Real(x) => Some(x.to_string()),
                ValueRef::Text(b) | ValueRef::Blob(b) => Some(String::from_utf8_lossy(b).into_owned()),
            })).collect::<Result<_, Error>>()?);
        }
        Ok(out)
    }
    pub fn last_id(&self) -> i64 { self.0.lock().unwrap().last_insert_rowid() }
}

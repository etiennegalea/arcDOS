use rusqlite::{Connection, params};

use super::{
    Result,
    catalog::{Action, Location, record_change},
};

// Entry queries consistently use `e`. Rules match complete path components.
pub(super) const INDEXING_ALLOWED: &str = "NOT EXISTS (
 SELECT 1 FROM entries p WHERE p.area=e.area AND p.indexing_disabled=1
 AND (p.path='' OR p.path=e.path OR (e.path>=p.path||'/' AND e.path<p.path||'0')))";
pub(super) const FACES_ALLOWED: &str = "NOT EXISTS (
 SELECT 1 FROM entries p WHERE p.area=e.area AND p.face_matching_disabled=1
 AND (p.path='' OR p.path=e.path OR (e.path>=p.path||'/' AND e.path<p.path||'0')))";

#[derive(Default, Clone, Copy)]
pub(super) struct State {
    pub indexing_disabled: bool,
    pub face_matching_disabled: bool,
    pub indexing_disabled_by_parent: bool,
    pub face_matching_disabled_by_parent: bool,
}

pub(super) fn explicit(conn: &Connection, id: &str) -> Result<(bool, bool)> {
    Ok(conn.query_row(
        "SELECT indexing_disabled, face_matching_disabled FROM entries WHERE id=?1",
        [id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?)
}

pub(super) fn state(conn: &Connection, location: &Location) -> Result<State> {
    Ok(conn.query_row(
        "SELECT coalesce(max(indexing_disabled),0), coalesce(max(face_matching_disabled),0),
           coalesce(max(indexing_disabled AND path<>?2),0),
           coalesce(max(face_matching_disabled AND path<>?2),0)
         FROM entries WHERE area=?1 AND (indexing_disabled=1 OR face_matching_disabled=1)
           AND (path='' OR path=?2 OR (?2>=path||'/' AND ?2<path||'0'))",
        params![location.area as i64, location.path],
        |row| {
            Ok(State {
                indexing_disabled: row.get(0)?,
                face_matching_disabled: row.get(1)?,
                indexing_disabled_by_parent: row.get(2)?,
                face_matching_disabled_by_parent: row.get(3)?,
            })
        },
    )?)
}

pub(super) fn set(
    conn: &Connection,
    id: &str,
    location: &Location,
    indexing: Option<bool>,
    faces: Option<bool>,
) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "UPDATE entries SET indexing_disabled=coalesce(?2,indexing_disabled),
          face_matching_disabled=coalesce(?3,face_matching_disabled) WHERE id=?1",
        params![id, indexing, faces],
    )?;
    let subtree = "e.area=?1 AND (?2='' OR e.path=?2 OR (e.path>=?2||'/' AND e.path<?2||'0'))";
    if indexing.is_some() {
        tx.execute(
            &format!(
                "DELETE FROM index_jobs WHERE entry_id IN (SELECT e.id FROM entries e
             WHERE {subtree} AND NOT ({INDEXING_ALLOWED}))"
            ),
            params![location.area as i64, location.path],
        )?;
        tx.execute(&format!(
            "INSERT INTO index_jobs (entry_id) SELECT e.id FROM entries e JOIN search_state s ON s.entry_id=e.id
             WHERE {subtree} AND e.path<>'' AND ({INDEXING_ALLOWED})
               AND (s.indexed_revision IS NULL OR s.indexed_revision<>s.revision OR s.indexed_path IS NOT e.path)
             ON CONFLICT(entry_id) DO NOTHING"
        ), params![location.area as i64, location.path])?;
    }
    record_change(&tx, id, Action::Modified)?;
    tx.commit()?;
    Ok(())
}

pub(super) fn pause_index(conn: &Connection, id: &str) -> Result<()> {
    conn.execute("DELETE FROM index_jobs WHERE entry_id=?1", [id])?;
    Ok(())
}

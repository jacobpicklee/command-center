//! Windows Search through its OLE DB provider. Create and use it on one thread with COM ready.

use super::{FileHit, path_of, sql};
use std::mem::{ManuallyDrop, offset_of};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Search::{
    DBACCESSOR_ROWDATA, DBBINDING, DBMEMOWNER_CLIENTOWNED, DBPARAMIO_NOTPARAM, DBPART_LENGTH, DBPART_STATUS,
    DBPART_VALUE, DBSTATUS_S_OK, DBTYPE_WSTR, HACCESSOR, IAccessor, ICommandText, IDBCreateCommand, IDBCreateSession,
    IDBInitialize, IDataInitialize, IRowset, MSDAINITIALIZE,
};
use windows::core::{GUID, IUnknown, Interface, Result, w};

/// "Whatever dialect the provider speaks"; the crate does not have it.
const DBGUID_DEFAULT: GUID = GUID::from_u128(0xc8b521fb_5cf3_11ce_ade5_00aa0044773d);

/// Where the provider puts one row.
#[repr(C)]
struct Row {
    url_status: u32,
    url_length: usize,
    url: [u16; 1040],
    kind_status: u32,
    kind_length: usize,
    kind: [u16; 64],
}

/// An open session, so typing does not connect again for every query.
pub struct Index {
    commands: IDBCreateCommand,
}

impl Index {
    pub fn open() -> Result<Index> {
        unsafe {
            let data: IDataInitialize = CoCreateInstance(&MSDAINITIALIZE, None, CLSCTX_INPROC_SERVER)?;
            let mut source = None;
            let provider = w!("provider=Search.CollatorDSO;EXTENDED PROPERTIES='Application=Windows';");
            data.GetDataSource(None, CLSCTX_INPROC_SERVER.0, provider, &IDBInitialize::IID, &mut source)?;
            let source: IDBInitialize = some(source)?.cast()?;
            source.Initialize()?;
            let sessions: IDBCreateSession = source.cast()?;
            let commands = sessions.CreateSession(None, &IDBCreateCommand::IID)?.cast()?;
            Ok(Index { commands })
        }
    }

    pub fn search(&self, text: &str) -> Result<Vec<FileHit>> {
        let Some(sql) = sql(text) else { return Ok(Vec::new()) };
        let sql = cc_base::wide(&sql);
        unsafe {
            let command: ICommandText = self.commands.CreateCommand(None, &ICommandText::IID)?.cast()?;
            command.SetCommandText(&DBGUID_DEFAULT, windows::core::PCWSTR(sql.as_ptr()))?;
            let mut rows = None;
            command.Execute(None, &IRowset::IID, None, None, Some(&mut rows))?;
            read(&some(rows)?.cast()?)
        }
    }
}

fn some(object: Option<IUnknown>) -> Result<IUnknown> {
    object.ok_or_else(windows::core::Error::empty)
}

/// Both columns as text. Column 0 would be the bookmark.
fn bindings() -> [DBBINDING; 2] {
    let column = |ordinal, status, length, value, size| DBBINDING {
        iOrdinal: ordinal,
        obValue: value,
        obLength: length,
        obStatus: status,
        pTypeInfo: ManuallyDrop::new(None),
        pObject: std::ptr::null_mut(),
        pBindExt: std::ptr::null_mut(),
        dwPart: (DBPART_VALUE.0 | DBPART_LENGTH.0 | DBPART_STATUS.0) as u32,
        dwMemOwner: DBMEMOWNER_CLIENTOWNED.0 as u32,
        eParamIO: DBPARAMIO_NOTPARAM.0 as u32,
        cbMaxLen: size,
        dwFlags: 0,
        wType: DBTYPE_WSTR.0 as u16,
        bPrecision: 0,
        bScale: 0,
    };
    [
        column(
            1,
            offset_of!(Row, url_status),
            offset_of!(Row, url_length),
            offset_of!(Row, url),
            size_of::<[u16; 1040]>(),
        ),
        column(
            2,
            offset_of!(Row, kind_status),
            offset_of!(Row, kind_length),
            offset_of!(Row, kind),
            size_of::<[u16; 64]>(),
        ),
    ]
}

/// The text of one column, unless it is missing or did not fit.
fn text(status: u32, bytes: usize, buffer: &[u16]) -> Option<String> {
    let units = buffer.get(..bytes / 2)?;
    (status == DBSTATUS_S_OK.0 as u32).then(|| String::from_utf16_lossy(units))
}

fn read(rows: &IRowset) -> Result<Vec<FileHit>> {
    let accessor: IAccessor = rows.cast()?;
    let bindings = bindings();
    let mut handle = HACCESSOR::default();
    unsafe {
        let flags = DBACCESSOR_ROWDATA.0 as u32;
        accessor.CreateAccessor(flags, bindings.len(), bindings.as_ptr(), 0, &mut handle, None)?;
    }
    let found = fetch(rows, handle);
    let _ = unsafe { accessor.ReleaseAccessor(handle, None) };
    found
}

fn fetch(rows: &IRowset, accessor: HACCESSOR) -> Result<Vec<FileHit>> {
    let mut found = Vec::new();
    let mut row =
        Box::new(Row { url_status: 0, url_length: 0, url: [0; 1040], kind_status: 0, kind_length: 0, kind: [0; 64] });
    loop {
        // The provider fills the array that the first slot points at; the slice length is the row count.
        let mut handles = [0usize; 32];
        let mut slots = [std::ptr::null_mut::<usize>(); 32];
        slots[0] = handles.as_mut_ptr();
        let mut count = 0;
        unsafe { rows.GetNextRows(0, 0, &mut count, &mut slots)? };
        if count == 0 {
            return Ok(found);
        }
        for &handle in handles.iter().take(count) {
            if unsafe { rows.GetData(handle, accessor, (&raw mut *row).cast()) }.is_err() {
                continue;
            }
            let url = text(row.url_status, row.url_length, &row.url);
            let kind = text(row.kind_status, row.kind_length, &row.kind);
            if let Some(path) = url.as_deref().and_then(path_of) {
                found.push(FileHit { path, folder: kind.as_deref() == Some("Directory") });
            }
        }
        unsafe {
            let none = std::ptr::null_mut();
            rows.ReleaseRows(count, handles.as_ptr(), std::ptr::null(), none, none)?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    /// Needs the Windows Search service. Without it the launcher shows no files, so this only reports.
    #[test]
    fn asks_the_real_index() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let started = std::time::Instant::now();
        let index = match Index::open() {
            Ok(index) => index,
            Err(e) => return println!("Windows Search is not available: {e}"),
        };
        println!("opened in {:?}", started.elapsed());
        for query in ["desktop", "readme", "a' OR '1'='1", "100%_", "[x]", "%%%", "___", "'''", "zzqqxxjj"] {
            let started = std::time::Instant::now();
            let hits = index.search(query).unwrap_or_else(|e| panic!("{query}: {e}"));
            println!("{query:14} {:2} rows in {:?}", hits.len(), started.elapsed());
            assert!(hits.len() <= 20);
            for hit in &hits {
                let name = hit.name().to_lowercase();
                let holds = query.split_whitespace().all(|w| name.contains(&w.to_lowercase()));
                assert!(holds, "{query} matched {}, so something was read as a wildcard", hit.path);
                assert!(std::path::Path::new(&hit.path).is_absolute(), "{}", hit.path);
            }
        }
    }
}

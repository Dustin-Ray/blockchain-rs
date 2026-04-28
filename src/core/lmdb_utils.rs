use lmdb::{Environment, Error as LmdbError};

/// Intelligently grows the LMDB map size when it's full.
///
/// Strategy:
/// - If under 1GB: double the current size
/// - If over 1GB: add 1GB at a time
pub fn grow_map_size_intelligently(env: &Environment) -> Result<(), LmdbError> {
    let current_size = env.info()?.map_size();
    let one_gb = 1024 * 1024 * 1024;

    let new_size = if current_size < one_gb {
        // Under 1GB: double the size
        current_size * 2
    } else {
        // Over 1GB: add 1GB at a time
        current_size + one_gb
    };

    env.set_map_size(new_size)?;
    Ok(())
}

/// Executes a function with automatic map size growth on MDB_MAP_FULL errors.
///
/// This will retry the operation with an increased map size if the database
/// runs out of space, using the intelligent growth strategy.
pub fn with_adaptive_map_size<F, T>(env: &Environment, mut f: F) -> Result<T, LmdbError>
where
    F: FnMut() -> Result<T, LmdbError>,
{
    loop {
        match f() {
            Ok(result) => return Ok(result),
            Err(LmdbError::MapFull) => {
                grow_map_size_intelligently(env)?;
                continue;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Creates an LMDB environment with a reasonable initial map size.
///
/// Starts with 64MB for small datasets, which will grow intelligently as needed.
pub fn create_lmdb_env(path: &std::path::Path, max_dbs: u32) -> Result<Environment, LmdbError> {
    let initial_size = 64 * 1024 * 1024; // 64MB initial size

    Environment::new()
        .set_max_dbs(max_dbs)
        .set_map_size(initial_size)
        .open(path)
}

use std::collections::HashSet;

/// Embedded files share one extraction directory, including on case-insensitive Windows volumes.
pub fn validate<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<(), String> {
    let mut seen = HashSet::new();
    for name in names {
        if !seen.insert(name.to_uppercase()) {
            return Err(format!(
                "duplicate embedded filename (case-insensitive): {name}"
            ));
        }
    }
    Ok(())
}

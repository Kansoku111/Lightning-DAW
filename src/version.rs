/// Stable versions only. Each part must fit in the Windows file version.
pub fn parse(text: &str) -> Option<[u16; 3]> {
    let mut parts = text.split('.');
    let mut version = [0; 3];
    for part in &mut version {
        let digits = parts.next()?;
        *part = digits.parse().ok()?;
        if part.to_string() != digits {
            return None;
        }
    }
    parts.next().is_none().then_some(version)
}

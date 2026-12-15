//! The layout enumeration protocol, independent of the platform calls so failures can be injected.

pub(crate) fn read<H: Copy + Default + PartialEq>(
    mut list: impl FnMut(Option<&mut [H]>) -> i32,
    current: impl FnOnce() -> Option<H>,
) -> std::io::Result<Vec<H>> {
    let count = list(None);
    if count <= 0 {
        return Err(std::io::Error::other("could not count the keyboard layouts"));
    }
    // The list may grow between the two calls. Leave room to detect a full buffer.
    let mut handles = vec![H::default(); count.saturating_add(1) as usize];
    let read = list(Some(&mut handles));
    if read <= 0 {
        return Err(std::io::Error::other("could not read the keyboard layouts"));
    }
    if read as usize >= handles.len() {
        return Err(std::io::Error::other("the keyboard layout list grew during enumeration"));
    }
    handles.truncate(read as usize);
    if let Some(current) = current()
        && !handles.contains(&current)
    {
        handles.push(current);
    }
    Ok(handles)
}

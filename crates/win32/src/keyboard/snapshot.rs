//! The layout enumeration protocol, independent of the platform calls so failures can be injected.

pub(crate) fn read<H: Copy + Default + PartialEq>(
    mut list: impl FnMut(Option<&mut [H]>) -> i32,
    current: impl FnOnce() -> Option<H>,
) -> std::io::Result<Vec<H>> {
    let count = list(None);
    if count <= 0 {
        return Err(std::io::Error::other("could not count the keyboard layouts"));
    }
    let mut handles = vec![H::default(); count as usize];
    let read = list(Some(&mut handles));
    if read <= 0 {
        return Err(std::io::Error::other("could not read the keyboard layouts"));
    }
    handles.truncate(read as usize);
    if let Some(current) = current()
        && !handles.contains(&current)
    {
        handles.push(current);
    }
    Ok(handles)
}

pub(crate) fn verify(expected: i32, actual: Option<i32>) -> Result<(), &'static str> {
    let _ = (expected, actual);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::verify;
    #[test]
    fn wrong_dpi_does_not_reach_seating_or_writes() {
        for stage in ["entry", "target"] {
            assert_eq!(verify(96, Some(144)), Err("scene_dpi_mismatch"), "{stage}");
            assert_eq!(verify(96, None), Err("scene_dpi_unverified"), "{stage}");
        }
        for dpi in [96, 120, 144] {
            assert_eq!(verify(dpi, Some(dpi)), Ok(()));
        }
    }
}

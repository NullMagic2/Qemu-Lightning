//! Client-only capture policy shared by the Windows worker and portable tests.
const PW_CLIENTONLY: u32 = 1;
const PW_RENDERFULLCONTENT: u32 = 2;

/// A failed paint returns None. A successful paint of an entirely zero DIB
/// can mean unsupported composition, so try the classic client path once.
/// Real black content must not freeze the window on the previous frame.
pub fn render(mut paint: impl FnMut(u32) -> Option<bool>) -> bool {
    match paint(PW_CLIENTONLY | PW_RENDERFULLCONTENT) {
        Some(true) => true,
        _ => paint(PW_CLIENTONLY).is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composited_client_uses_one_paint_without_guest_chrome() {
        let mut calls = Vec::new();
        assert!(render(|flags| {
            calls.push(flags);
            Some(true)
        }));
        assert_eq!(calls, [3]);
    }

    #[test]
    fn retry_blank_or_unsupported_paint_without_exposing_other_windows() {
        for first in [None, Some(false)] {
            for retry in [Some(true), Some(false), None] {
                let mut calls = Vec::new();
                assert_eq!(
                    render(|flags| {
                        calls.push(flags);
                        if calls.len() == 1 {
                            first
                        } else {
                            retry
                        }
                    }),
                    retry.is_some()
                );
                assert_eq!(calls, [3, 1]);
            }
        }
    }
}

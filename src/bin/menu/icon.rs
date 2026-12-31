//! The menu bar / tray icon.

use tray_icon::Icon;

/// The menu bar icon, drawn in code so there's no image file to ship: a
/// small terminal window with a ">_" prompt. 36×36 pixels so it's sharp on
/// Retina screens (macOS shows it at 18×18 points). Only the shape matters;
/// macOS colours it to match the menu bar.
///
/// This is deliberately not the app icon (the kelpie drawn by
/// scripts/make-icon.py): menu bar and tray icons are tiny and one
/// colour, where a ">_" stays readable and a dog wouldn't. Windows and
/// Linux trays show this same glyph.
pub fn icon(colour: [u8; 4]) -> Icon {
    const N: i32 = 36;
    let mut px = vec![0u8; (N * N * 4) as usize];
    let mut set = |x: i32, y: i32| {
        if (0..N).contains(&x) && (0..N).contains(&y) {
            let i = ((y * N + x) * 4) as usize;
            px[i..i + 4].copy_from_slice(&colour);
        }
    };
    // Window outline: a rectangle with rounded corners, 3 pixels thick.
    for y in 4..32 {
        for x in 2..34 {
            let edge = !(5..31).contains(&x) || !(7..29).contains(&y);
            let corner = !(4..=31).contains(&x) && !(6..=29).contains(&y);
            if edge && !corner {
                set(x, y);
            }
        }
    }
    // A ">" chevron.
    for i in 0..6 {
        for t in 0..3 {
            set(9 + i + t, 12 + i);
            set(9 + i + t, 23 - i);
        }
    }
    // An "_" cursor.
    for x in 19..27 {
        for y in 21..24 {
            set(x, y);
        }
    }
    Icon::from_rgba(px, N as u32, N as u32).expect("icon is a valid size")
}

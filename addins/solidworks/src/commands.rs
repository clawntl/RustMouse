//! SolidWorks' commands as the items of its menus. Posting those is what the
//! stock add-in does (`0x240d0`), and quicker than `ISldWorks.RunCommand`.

/// The `WM_COMMAND` of a command (`swCommands_e`), if it is known.
pub fn menu(command: i32) -> Option<usize> {
    include_str!("commands.tsv").lines().find_map(|line| {
        let (number, menu) = line.split_once('\t')?;
        (number.parse() == Ok(command)).then(|| menu.parse().ok())?
    })
}

#[cfg(test)]
mod tests {
    use super::menu;

    #[test]
    fn known_commands() {
        // The standard views and fit, which the stock add-in also has in its
        // code, Full Screen, and the shortcut bar.
        assert_eq!(menu(161), Some(0x832B));
        assert_eq!(menu(167), Some(0x8331));
        assert_eq!(menu(332), Some(0x8534));
        assert_eq!(menu(619), Some(0xD1D3));
        assert_eq!(menu(1_037_995), Some(0x946B));
        assert_eq!(menu(0), Some(57601));
        assert_eq!(menu(-1), None);
        assert_eq!(menu(4000), None);
    }

    #[test]
    fn every_command_of_the_settings_window_is_known() {
        let list = include_str!("../../../bins/rmservice/src/commands/solidworks.tsv");
        let ids = list.lines().filter_map(|l| l.split('\t').nth(1));
        let ids: Vec<_> = ids.filter_map(|id| id.strip_prefix("APP_")).collect();
        assert!(ids.len() > 100);
        for id in ids {
            assert!(menu(id.parse().unwrap()).is_some(), "APP_{id}");
        }
    }
}

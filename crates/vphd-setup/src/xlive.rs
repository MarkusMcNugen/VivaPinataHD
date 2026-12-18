//! XLiveLessNess accounts: the XUID a player name gives, names that reach a saved account's XUID,
//! and the accounts the game's saves belong to.
//!
//! XLiveLessNess gives a player the XUID 0xE000000000000000 | CRC32(name), CRC32 as zlib computes
//! it over the name's ASCII bytes. The game locks each save to its player's XUID, which is the
//! number in the profile's file name, `<XUID>-Viva Pinata Settings.VivaProfile`. A name whose
//! CRC32 equals the low half of such an XUID makes XLiveLessNess present that account, so its saves
//! open unchanged. That reaches the accounts offline xlive setups use (XUIDs 0xE0000000xxxxxxxx),
//! not online Games for Windows LIVE accounts (0x0009...).

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

/// The high half of every XUID XLiveLessNess gives.
const OFFLINE_HIGH: u64 = 0xE000_0000;
/// The longest player name XLiveLessNess keeps.
pub const MAX_NAME: usize = 15;
/// Letters or digits appended to a name to reach a saved account: 2 chosen, 4 worked out.
pub const CODE_LEN: usize = 6;
const ALNUM: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
}

const TABLE: [u32; 256] = crc_table();

/// The CRC register after `bytes`, starting from `reg`.
fn crc_run(mut reg: u32, bytes: &[u8]) -> u32 {
    for &b in bytes {
        reg = (reg >> 8) ^ TABLE[((reg ^ u32::from(b)) & 0xFF) as usize];
    }
    reg
}

/// CRC32 as zlib computes it.
pub fn crc32(bytes: &[u8]) -> u32 {
    !crc_run(0xFFFF_FFFF, bytes)
}

/// The XUID XLiveLessNess gives a player named `name`.
pub fn xuid_of(name: &str) -> u64 {
    0xE000_0000_0000_0000 | u64::from(crc32(name.as_bytes()))
}

/// Whether XLiveLessNess can present the account `xuid`.
pub fn reachable(xuid: u64) -> bool {
    xuid >> 32 == OFFLINE_HIGH
}

/// The four bytes that take the CRC register from `reg` to `goal`. Each table entry's top byte is
/// different, so working back from `goal` names the entry each byte must select.
fn four_bytes(mut reg: u32, goal: u32) -> [u8; 4] {
    let mut indexes = [0usize; 4];
    let mut back = goal;
    for k in (0..4).rev() {
        let top = back >> 24;
        let index = TABLE.iter().position(|entry| entry >> 24 == top).unwrap_or_else(|| unreachable!("every top byte names one entry"));
        indexes[k] = index;
        back = (back ^ TABLE[index]) << 8;
    }
    let mut out = [0u8; 4];
    for (k, index) in indexes.into_iter().enumerate() {
        let byte = ((reg ^ index as u32) & 0xFF) as u8;
        out[k] = byte;
        reg = crc_run(reg, &[byte]);
    }
    out
}

/// A player name for the account `xuid`: `prefix`, two letters or digits, and four more worked out
/// so XLiveLessNess gives the name that XUID. The same prefix and account always give the same name.
pub fn name_for(prefix: &str, xuid: u64) -> Result<String, String> {
    if !reachable(xuid) {
        return Err(format!("Account {xuid:016X} is an online Games for Windows LIVE account, which XLiveLessNess cannot present."));
    }
    if prefix.is_empty() || !prefix.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err("A player name that keeps saves uses letters and digits only.".into());
    }
    if prefix.len() + CODE_LEN > MAX_NAME {
        return Err(format!("A player name that keeps saves has at most {} letters before its code.", MAX_NAME - CODE_LEN));
    }
    let goal = !(xuid as u32);
    for &a in ALNUM {
        for &b in ALNUM {
            let head = [prefix.as_bytes(), &[a, b]].concat();
            let tail = four_bytes(crc_run(0xFFFF_FFFF, &head), goal);
            if tail.iter().all(|t| ALNUM.contains(t)) {
                let name = String::from_utf8([head, tail.to_vec()].concat()).map_err(|e| e.to_string())?;
                return Ok(name);
            }
        }
    }
    Err(format!("No name starting {prefix} reaches account {xuid:016X}; try another name."))
}

/// An account the game has saved a profile for.
#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub xuid: u64,
    /// The profile's file name.
    pub profile: String,
}

/// The accounts with a profile in `saves`'s Profiles folder, and a note for each file there that
/// is not a profile.
pub fn accounts(saves: &Path) -> Result<(Vec<Account>, Vec<String>), String> {
    let dir = saves.join("Profiles");
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok((Vec::new(), Vec::new())),
        Err(e) => return Err(format!("The files in {} cannot be listed. Windows reported: {e}", dir.display())),
    };
    let (mut found, mut notes) = (Vec::new(), Vec::new());
    for entry in entries {
        let entry = entry.map_err(|e| format!("The files in {} cannot be listed. Windows reported: {e}", dir.display()))?;
        let profile = entry.file_name().to_string_lossy().to_string();
        let Some((number, _)) = profile.strip_suffix(".VivaProfile").and_then(|stem| stem.split_once('-')) else {
            notes.push(format!("{profile} in the Profiles folder is not a profile."));
            continue;
        };
        match number.parse::<u64>() {
            Ok(xuid) => found.push(Account { xuid, profile }),
            Err(e) => notes.push(format!("{profile} does not start with an account number ({e}).")),
        }
    }
    found.sort_by_key(|a| a.xuid);
    Ok((found, notes))
}

/// `config`, an XLiveLessNess config, with player 1 named `name`.
pub fn with_username(config: &str, name: &str) -> String {
    let mut set = false;
    let mut out: Vec<String> = config
        .lines()
        .map(|line| {
            if line.trim_start().starts_with("xlive_username_p1") {
                set = true;
                format!("xlive_username_p1 = {name}")
            } else {
                line.to_string()
            }
        })
        .collect();
    if !set {
        out.push(format!("xlive_username_p1 = {name}"));
    }
    out.join("\n") + "\n"
}

/// The Windows user name as a player name: its letters and digits, at most `max` of them, or
/// Player1 when it has none.
pub fn default_name(max: usize) -> Result<String, String> {
    let user = std::env::var("USERNAME").map_err(|e| format!("The Windows user name cannot be read ({e}), so the player name starts as Player1."))?;
    let name: String = user.chars().filter(char::is_ascii_alphanumeric).take(max).collect();
    Ok(if name.is_empty() { "Player1".chars().take(max).collect() } else { name })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_give_the_xuids_xlivelessness_gives() {
        assert_eq!(xuid_of("Player1"), 16140901066393868934, "Player1, seen in XLiveLessNess's own profile files");
        assert_eq!(xuid_of("Tester"), 16140901068723475315, "Tester's profile file name");
        assert_eq!(xuid_of("Player1tFmdvu"), 0xE000_0000_DEAD_BEEF, "the name that opened the owner's garden");
    }

    #[test]
    fn a_name_reaches_an_offline_account_and_never_an_online_one() -> Result<(), String> {
        let name = name_for("Markus", 0xE000_0000_DEAD_BEEF)?;
        assert!(name.starts_with("Markus") && name.len() == 6 + CODE_LEN, "{name}");
        assert!(name.bytes().all(|b| b.is_ascii_alphanumeric()), "{name}");
        assert_eq!(xuid_of(&name), 0xE000_0000_DEAD_BEEF, "{name}");
        assert_eq!(name_for("Markus", 0xE000_0000_DEAD_BEEF)?, name, "the same name every time");
        assert!(name_for("Markus", 0x0009_0000_0123_4567).is_err(), "an online account");
        assert!(name_for("Markus Long", 0xE000_0000_DEAD_BEEF).is_err(), "a space");
        assert!(name_for("TenLetters", 0xE000_0000_DEAD_BEEF).is_err(), "too long for the code");
        Ok(())
    }

    #[test]
    fn profiles_name_their_accounts() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("vphd-setup-accounts-{}", std::process::id()));
        let profiles = dir.join("Profiles");
        fs::create_dir_all(&profiles).map_err(|e| e.to_string())?;
        for name in ["16140901068231786223-Viva Pinata Settings.VivaProfile", "2533274790395904-Viva Pinata Settings.VivaProfile", "notes.txt"] {
            fs::write(profiles.join(name), b"x").map_err(|e| e.to_string())?;
        }
        let (found, notes) = accounts(&dir)?;
        fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
        assert_eq!(found.iter().map(|a| a.xuid).collect::<Vec<_>>(), vec![2533274790395904, 0xE000_0000_DEAD_BEEF]);
        assert!(!reachable(found[0].xuid) && reachable(found[1].xuid));
        assert_eq!(notes.len(), 1, "{notes:?}");
        Ok(())
    }

    #[test]
    fn the_config_gets_the_player_name() {
        let shipped = "[XLLN-Config-Version:1.6.2.1]\nxlive_net_disable = 1\nxlive_username_p1 = Player1\nxlive_user_auto_login_p1 = 1\n";
        assert_eq!(with_username(shipped, "Markus"), "[XLLN-Config-Version:1.6.2.1]\nxlive_net_disable = 1\nxlive_username_p1 = Markus\nxlive_user_auto_login_p1 = 1\n");
        assert!(with_username("[XLLN-Config-Version:1.6.2.1]\n", "Markus").ends_with("xlive_username_p1 = Markus\n"));
    }
}

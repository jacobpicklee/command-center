//! Changes to the accounts and groups in the config.

use cc_core::{GameAccount, GameGroup, Games};

/// Nothing happens if it is there already.
pub fn add_account(games: &mut Games, account: GameAccount) {
    if !games.accounts.iter().any(|a| a.game == account.game && a.name == account.name) {
        games.accounts.push(account);
    }
}

/// Keeps its place in the list, and in the groups it is in.
pub fn change_account(games: &mut Games, from: &str, to: GameAccount) {
    for group in games.groups.iter_mut().filter(|g| g.game == to.game) {
        group.accounts.iter_mut().filter(|a| *a == from).for_each(|a| a.clone_from(&to.name));
    }
    if let Some(account) = games.accounts.iter_mut().find(|a| a.game == to.game && a.name == from) {
        *account = to;
    }
}

/// Also from every group. A group that has nobody left stays, so the user can fill it again.
pub fn remove_account(games: &mut Games, game: &str, name: &str) {
    games.accounts.retain(|a| a.game != game || a.name != name);
    for group in games.groups.iter_mut().filter(|g| g.game == game) {
        group.accounts.retain(|a| a != name);
    }
}

/// `from` is the group it replaces. Without one, it is new.
pub fn save_group(games: &mut Games, from: Option<&str>, group: GameGroup) {
    match games.groups.iter_mut().find(|g| g.game == group.game && Some(g.name.as_str()) == from) {
        Some(old) => *old = group,
        None => games.groups.push(group),
    }
}

pub fn remove_group(games: &mut Games, game: &str, name: &str) {
    games.groups.retain(|g| g.game != game || g.name != name);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(game: &str, name: &str) -> GameAccount {
        GameAccount { game: game.into(), name: name.into(), slot: None }
    }

    fn group(game: &str, name: &str, accounts: &[&str]) -> GameGroup {
        GameGroup { game: game.into(), name: name.into(), accounts: accounts.iter().map(|a| a.to_string()).collect() }
    }

    /// Two games that use the same names.
    fn games() -> Games {
        Games {
            accounts: vec![account("x", "a"), account("y", "a"), account("x", "b")],
            groups: vec![group("x", "g", &["b", "a"]), group("y", "g", &["a"])],
        }
    }

    #[test]
    fn accounts() {
        let mut g = games();
        add_account(&mut g, account("x", "a"));
        assert_eq!(g, games(), "already there");
        add_account(&mut g, account("x", "c"));
        assert_eq!(g.accounts.len(), 4);
        change_account(&mut g, "a", GameAccount { slot: Some(2), ..account("x", "z") });
        assert_eq!((g.accounts[0].name.as_str(), g.accounts[0].slot), ("z", Some(2)));
        assert_eq!(g.groups, [group("x", "g", &["b", "z"]), group("y", "g", &["a"])]);
        remove_account(&mut g, "x", "z");
        remove_account(&mut g, "x", "b");
        assert_eq!(g.accounts, [account("y", "a"), account("x", "c")]);
        assert_eq!(g.groups, [group("x", "g", &[]), group("y", "g", &["a"])]);
    }

    #[test]
    fn groups() {
        let mut g = games();
        save_group(&mut g, Some("g"), group("x", "h", &["a"]));
        save_group(&mut g, None, group("x", "i", &["b"]));
        assert_eq!(g.groups, [group("x", "h", &["a"]), group("y", "g", &["a"]), group("x", "i", &["b"])]);
        remove_group(&mut g, "y", "g");
        remove_group(&mut g, "y", "h");
        assert_eq!(g.groups.len(), 2);
    }
}

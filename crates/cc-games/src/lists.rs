//! Changes to the accounts in the config.

use cc_core::{GameAccount, Games};

/// Nothing happens if it is there already.
pub fn add_account(games: &mut Games, account: GameAccount) {
    if !games.accounts.iter().any(|a| a.game == account.game && a.name == account.name) {
        games.accounts.push(account);
    }
}

/// Keeps its place in the list.
pub fn change_account(games: &mut Games, from: &str, to: GameAccount) {
    if let Some(account) = games.accounts.iter_mut().find(|a| a.game == to.game && a.name == from) {
        *account = to;
    }
}

pub fn remove_account(games: &mut Games, game: &str, name: &str) {
    games.accounts.retain(|a| a.game != game || a.name != name);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(game: &str, name: &str) -> GameAccount {
        GameAccount { game: game.into(), name: name.into(), slot: None }
    }

    /// Two games that use the same names.
    fn games() -> Games {
        Games { accounts: vec![account("x", "a"), account("y", "a"), account("x", "b")] }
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
        remove_account(&mut g, "x", "z");
        remove_account(&mut g, "x", "b");
        assert_eq!(g.accounts, [account("y", "a"), account("x", "c")]);
    }
}

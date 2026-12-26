use std::sync::Arc;

use feed::catalog::{Client, Session};
use rune::El;
use rune_kit::Kit;

use super::Prefs;
use super::parts::Blocks;
use crate::ui::accounts::{self, Accounts, Reads};
use crate::ui::delivery::{self, Asked};

pub const TAB: usize = super::TABS.len();

impl Reads for Prefs {
    fn accounts(&self) -> &Accounts {
        &self.accounts
    }

    fn accounts_mut(&mut self) -> &mut Accounts {
        &mut self.accounts
    }

    fn client(&self) -> Option<&Client> {
        self.client.as_ref()
    }

    fn now(&self) -> time::OffsetDateTime {
        self.minute
    }

    fn chats(&self) -> Arc<Vec<Session>> {
        super::overview::chats()
    }

    fn recorded(&self, _: &str) -> Option<String> {
        None
    }

    fn may_plan(&mut self) -> bool {
        true
    }

    fn away(&self) -> bool {
        super::standing::away(self)
    }

    fn show(&mut self, chat: &str) {
        delivery::ask(Asked::ShowChat(chat.to_string()));
        super::touch::away(self);
    }
}

pub fn opened(s: &mut Prefs) {
    if s.tab == TAB {
        accounts::start(s);
    } else if s.accounts.open {
        accounts::close(s);
    }
}

pub fn page(s: &Prefs, layer: &mut Vec<El>, k: &Kit) -> Blocks {
    if let Some(p) = &s.accounts.planning {
        accounts::sheet(s, p, layer, k);
    }
    accounts::more(s, layer, k);
    let (mut all, first) = accounts::blocks(s, k);
    let rest = all.split_off(first);
    let listed = |blocks: Vec<El>| (!blocks.is_empty()).then(|| accounts::list(blocks));
    Blocks { gap: accounts::GAP, ..Blocks::new(listed(all), listed(rest).into_iter().collect()) }
}

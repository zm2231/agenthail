use rune::Color;
use rune_kit::{Kit, TextRole, TextRoles};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Meta,
    Link,
    Code,
    Working,
    Added,
    Removed,
    Peer,
    NeedsAttention,
    Done,
    Error,
}

impl Role {
    pub const ALL: [Role; 10] = [Role::Meta, Role::Link, Role::Code, Role::Working, Role::Added, Role::Removed, Role::Peer, Role::NeedsAttention, Role::Done, Role::Error];
}

#[derive(Clone, Copy, Debug, PartialEq, Hash)]
pub struct Roles {
    pub meta: Color,
    pub link: Color,
    pub code: Color,
    pub working: Color,
    pub added: Color,
    pub removed: Color,
    pub peer: Color,
    pub needs_attention: Color,
    pub done: Color,
    pub error: Color,
}

impl Roles {
    pub fn of(k: &Kit) -> Roles {
        let c = &k.c;
        Roles {
            meta: k.role_color(TextRole::Meta),
            link: k.role_color(TextRole::Link),
            code: k.role_color(TextRole::Code),
            working: c.text_muted,
            added: k.role_color(TextRole::Added),
            removed: k.role_color(TextRole::Removed),
            peer: c.text_base,
            needs_attention: c.warning.fg,
            done: c.text_faint,
            error: k.role_color(TextRole::Error),
        }
    }

    pub fn get(&self, role: Role) -> Color {
        match role {
            Role::Meta => self.meta,
            Role::Link => self.link,
            Role::Code => self.code,
            Role::Working => self.working,
            Role::Added => self.added,
            Role::Removed => self.removed,
            Role::Peer => self.peer,
            Role::NeedsAttention => self.needs_attention,
            Role::Done => self.done,
            Role::Error => self.error,
        }
    }

    pub fn set(&mut self, role: Role, color: Color) {
        let slot = match role {
            Role::Meta => &mut self.meta,
            Role::Link => &mut self.link,
            Role::Code => &mut self.code,
            Role::Working => &mut self.working,
            Role::Added => &mut self.added,
            Role::Removed => &mut self.removed,
            Role::Peer => &mut self.peer,
            Role::NeedsAttention => &mut self.needs_attention,
            Role::Done => &mut self.done,
            Role::Error => &mut self.error,
        };
        *slot = color;
    }

    pub fn map(mut self, f: impl Fn(Color) -> Color) -> Roles {
        for role in Role::ALL {
            self.set(role, f(self.get(role)));
        }
        self
    }

    pub fn kit(&self) -> TextRoles {
        TextRoles { meta: Some(self.meta), link: Some(self.link), code: Some(self.code), added: Some(self.added), removed: Some(self.removed), error: Some(self.error) }
    }
}

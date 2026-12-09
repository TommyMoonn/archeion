use std::{fmt, io};

use serde::{Deserialize, Serialize};

use crate::durable_commit::Revision;

/// A context where a configurable command may be available. Action handlers also
/// check their own prerequisites and the active focus and transient surface.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShortcutContext {
    Library,
    Folders,
    Reader,
    ManagedReader,
    Settings,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShortcutScope {
    SupportedWindows,
    Contexts(&'static [ShortcutContext]),
}

impl ShortcutScope {
    pub fn allows(self, context: ShortcutContext) -> bool {
        match self {
            Self::SupportedWindows => true,
            Self::Contexts(contexts) => contexts.contains(&context),
        }
    }

    fn overlaps(self, other: Self) -> bool {
        match self {
            Self::SupportedWindows => true,
            Self::Contexts(contexts) => contexts.iter().any(|&context| other.allows(context)),
        }
    }

    fn reader_only(self) -> bool {
        match self {
            Self::SupportedWindows => false,
            Self::Contexts(contexts) => contexts
                .iter()
                .all(|context| matches!(context, Reader | ManagedReader)),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ShortcutBinding {
    /// Windows key equivalent in the US layout, with Shift stored separately.
    /// Convert native layout-specific events to this identity before capture.
    pub key: String,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub windows: bool,
}

impl ShortcutBinding {
    fn default_chord(key: &str, ctrl: bool, shift: bool) -> Self {
        Self {
            key: key.into(),
            ctrl,
            shift,
            alt: false,
            windows: false,
        }
    }

    fn normalized(mut self) -> Self {
        self.key.make_ascii_lowercase();
        // GPUI Windows maps both forms to the same virtual key and Shift state.
        const BASE: [u8; 21] = *b"`1234567890-=[]\\;',./";
        const SHIFTED: [u8; 21] = *b"~!@#$%^&*()_+{}|:\"<>?";
        if let [key] = self.key.as_bytes()
            && let Some(index) = SHIFTED.iter().position(|shifted| shifted == key)
        {
            self.key = char::from(BASE[index]).to_string();
            self.shift = true;
        }
        self
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutOverride {
    #[default]
    #[serde(skip_deserializing)]
    Default,
    Cleared,
    Binding(ShortcutBinding),
}

impl ShortcutOverride {
    fn is_default(&self) -> bool {
        matches!(self, Self::Default)
    }
}

use ShortcutContext::{Folders, Library, ManagedReader, Reader, Settings};
use ShortcutScope::{Contexts, SupportedWindows};

// CMD-005 is the only inventory of configurable commands. Fixed interaction
// keys remain outside this record and cannot be targeted by a mutation.
macro_rules! shortcuts {
    ($($command:ident => $field:ident, $id:literal, $label:literal, $scope:expr,
        ($key:literal, $ctrl:literal, $shift:literal);)+) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
        pub enum ShortcutCommand {
            $(#[serde(rename = $id)] $command,)+
        }

        impl ShortcutCommand {
            pub const ALL: &[Self] = &[$(Self::$command,)+];

            pub fn label(self) -> &'static str {
                match self { $(Self::$command => $label,)+ }
            }

            pub fn scope(self) -> ShortcutScope {
                match self { $(Self::$command => $scope,)+ }
            }

            pub fn default_binding(self) -> ShortcutBinding {
                match self {
                    $(Self::$command => ShortcutBinding::default_chord($key, $ctrl, $shift),)+
                }
            }
        }

        #[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
        #[serde(deny_unknown_fields)]
        pub struct ShortcutOverrides {
            $(
                #[serde(rename = $id, default, skip_serializing_if = "ShortcutOverride::is_default")]
                $field: ShortcutOverride,
            )+
        }

        impl ShortcutOverrides {
            pub fn state(&self, command: ShortcutCommand) -> &ShortcutOverride {
                match command { $(ShortcutCommand::$command => &self.$field,)+ }
            }

            fn state_mut(&mut self, command: ShortcutCommand) -> &mut ShortcutOverride {
                match command { $(ShortcutCommand::$command => &mut self.$field,)+ }
            }
        }

        #[derive(Clone, Copy, Default, Deserialize, Serialize)]
        #[serde(deny_unknown_fields)]
        pub(super) struct ShortcutRevisions {
            $(#[serde(rename = $id)] $field: Revision,)+
        }

        impl ShortcutRevisions {
            fn field(&mut self, command: ShortcutCommand) -> &mut Revision {
                match command { $(ShortcutCommand::$command => &mut self.$field,)+ }
            }

            fn set_all(&mut self, value: Revision) {
                $(self.$field = value;)+
            }
        }
    };
}

shortcuts! {
    OpenQuickActions => quick_actions, "system.quick-actions", "Open Quick Actions",
        SupportedWindows, ("p", true, true);
    OpenSettings => settings, "system.open-settings", "Open Settings",
        SupportedWindows, (",", true, false);
    FocusSearch => focus_search, "surface.focus-search", "Focus search",
        Contexts(&[Library, Folders, Reader, ManagedReader, Settings]), ("f", true, false);
    ToggleSidebar => sidebar, "library.toggle-sidebar", "Toggle sidebar",
        Contexts(&[Library, Folders]), ("b", true, false);
    ToggleBookNavigation => book_navigation, "reader.open-toc", "Toggle book navigation",
        Contexts(&[Reader, ManagedReader]), ("t", false, false);
    ToggleAnnotations => annotations, "reader.open-annotations", "Toggle annotations",
        Contexts(&[ManagedReader]), ("a", false, false);
    ToggleBookmark => bookmark, "reader.toggle-bookmark", "Toggle bookmark",
        Contexts(&[ManagedReader]), ("b", false, false);
    ToggleReaderSettings => reader_settings, "reader.open-reading-settings", "Toggle Reader settings",
        Contexts(&[Reader, ManagedReader]), ("s", false, false);
}

#[derive(Clone, Debug)]
pub enum ShortcutChange {
    Bind(ShortcutCommand, ShortcutBinding),
    Clear(ShortcutCommand),
    Reset(ShortcutCommand),
    ResetAll,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShortcutValidationError {
    InvalidKey,
    ControlRequired,
    ReaderLetterOrDigitRequired,
    ReservedSystemOrAssistive,
    ReservedEditing,
    FixedInteraction,
    Conflict {
        command: ShortcutCommand,
        other: ShortcutCommand,
    },
}

impl fmt::Display for ShortcutValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::InvalidKey => f.write_str("choose a supported printable shortcut key"),
            Self::ControlRequired => f.write_str("this command requires Ctrl"),
            Self::ReaderLetterOrDigitRequired => {
                f.write_str("a Reader shortcut without Ctrl requires a letter or digit")
            }
            Self::ReservedSystemOrAssistive => {
                f.write_str("the shortcut is reserved for system or assistive interactions")
            }
            Self::ReservedEditing => f.write_str("the shortcut is reserved for text editing"),
            Self::FixedInteraction => f.write_str("the shortcut uses a fixed interaction key"),
            Self::Conflict { command, other } => {
                write!(f, "{} conflicts with {}", command.label(), other.label())
            }
        }
    }
}

impl std::error::Error for ShortcutValidationError {}

impl ShortcutOverrides {
    pub fn effective_binding(&self, command: ShortcutCommand) -> Option<ShortcutBinding> {
        match self.state(command) {
            ShortcutOverride::Default => Some(command.default_binding()),
            ShortcutOverride::Cleared => None,
            ShortcutOverride::Binding(binding) => Some(binding.clone()),
        }
    }

    /// The command a key press runs in `context`, if any. Validation keeps the
    /// effective bindings of overlapping scopes distinct, so at most one
    /// command matches.
    pub fn command_for(
        &self,
        pressed: ShortcutBinding,
        context: ShortcutContext,
    ) -> Option<ShortcutCommand> {
        let pressed = pressed.normalized();
        ShortcutCommand::ALL.iter().copied().find(|&command| {
            command.scope().allows(context)
                && self.effective_binding(command).as_ref() == Some(&pressed)
        })
    }

    /// Preview against this snapshot. A commit repeats validation under the store lock.
    pub fn validate_binding(
        &self,
        command: ShortcutCommand,
        binding: ShortcutBinding,
    ) -> Result<ShortcutBinding, ShortcutValidationError> {
        let binding = binding.normalized();
        validate_key(command, &binding)?;
        self.check_conflict(command, &binding)?;
        Ok(binding)
    }

    pub(super) fn validate_saved(&self) -> io::Result<()> {
        for &command in ShortcutCommand::ALL {
            if let ShortcutOverride::Binding(binding) = self.state(command) {
                validate_key(command, binding)
                    .and_then(|()| self.check_conflict(command, binding))
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                if *binding != binding.clone().normalized() || *binding == command.default_binding()
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "noncanonical shortcut override",
                    ));
                }
            }
        }
        Ok(())
    }

    fn check_conflict(
        &self,
        command: ShortcutCommand,
        binding: &ShortcutBinding,
    ) -> Result<(), ShortcutValidationError> {
        for &other in ShortcutCommand::ALL {
            if other != command
                && command.scope().overlaps(other.scope())
                && self.effective_binding(other).as_ref() == Some(binding)
            {
                return Err(ShortcutValidationError::Conflict { command, other });
            }
        }
        Ok(())
    }

    pub(super) fn apply(
        &mut self,
        change: ShortcutChange,
        revisions: &mut ShortcutRevisions,
        mut expected: Option<ShortcutRevisions>,
    ) -> io::Result<Revision> {
        let invalid = |error| io::Error::new(io::ErrorKind::InvalidInput, error);
        let (command, state) = match change {
            ShortcutChange::Bind(command, binding) => {
                let binding = self.validate_binding(command, binding).map_err(invalid)?;
                let state = if binding == command.default_binding() {
                    ShortcutOverride::Default
                } else {
                    ShortcutOverride::Binding(binding)
                };
                (command, state)
            }
            ShortcutChange::Clear(command) => (command, ShortcutOverride::Cleared),
            ShortcutChange::Reset(command) => {
                self.check_conflict(command, &command.default_binding())
                    .map_err(invalid)?;
                (command, ShortcutOverride::Default)
            }
            ShortcutChange::ResetAll => {
                let mut newest = Revision::default();
                for &command in ShortcutCommand::ALL {
                    newest = newest.max(
                        revisions
                            .field(command)
                            .advance(expected.as_mut().map(|old| *old.field(command)))?,
                    );
                }
                revisions.set_all(newest);
                *self = Self::default();
                return Ok(newest);
            }
        };
        let current = revisions.field(command);
        *current = current.advance(expected.as_mut().map(|old| *old.field(command)))?;
        *self.state_mut(command) = state;
        Ok(*current)
    }
}

fn validate_key(
    command: ShortcutCommand,
    binding: &ShortcutBinding,
) -> Result<(), ShortcutValidationError> {
    use ShortcutValidationError::*;

    let key = binding.key.as_str();
    if matches!(
        key,
        "escape"
            | "esc"
            | "enter"
            | " "
            | "space"
            | "spacebar"
            | "arrowup"
            | "arrowdown"
            | "arrowleft"
            | "arrowright"
            | "up"
            | "down"
            | "left"
            | "right"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "f2"
            | "delete"
            | "contextmenu"
            | "tab"
    ) || (key == "f10" && binding.shift)
    {
        return Err(FixedInteraction);
    }
    if binding.alt
        || binding.windows
        || matches!(
            key,
            "capslock" | "numlock" | "scrolllock" | "printscreen" | "pause"
        )
        || key
            .strip_prefix('f')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (1..=24).contains(&n))
        || (binding.ctrl
            && matches!(
                (binding.shift, key),
                (false, "l" | "n" | "p" | "r" | "t" | "w") | (true, "i" | "r")
            ))
    {
        return Err(ReservedSystemOrAssistive);
    }
    if (binding.ctrl
        && matches!(
            (binding.shift, key),
            (
                false,
                "a" | "c" | "v" | "x" | "y" | "z" | "backspace" | "insert"
            ) | (true, "v" | "z")
        ))
        || (binding.shift && key == "insert")
    {
        return Err(ReservedEditing);
    }
    let [character] = key.as_bytes() else {
        return Err(InvalidKey);
    };
    if !character.is_ascii_graphic() {
        return Err(InvalidKey);
    }
    if !binding.ctrl {
        if !command.scope().reader_only() {
            return Err(ControlRequired);
        }
        if !character.is_ascii_alphanumeric() {
            return Err(ReaderLetterOrDigitRequired);
        }
    }
    Ok(())
}

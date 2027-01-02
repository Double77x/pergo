//! Column definitions shared by every table view.

/// A column in any table of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gui) enum Column {
    Name,
    Id,
    Source,
    Publisher,
    Version,
    Size,
    Installed,
    Website,
    Comment,
    Installer,
    Scope,
    Arch,
    Location,
    Uninstall,
    RegistryKey,
    Command,
    Description,
    Status,
    Account,
    Type,
    Start,
    Details,
    Files,
    Path,
    Released,
    Rule,
    Modified,
}

impl Column {
    /// Column for a config key, if the key belongs to a known table column.
    pub(in crate::gui) fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "name" => Self::Name,
            "id" => Self::Id,
            "source" => Self::Source,
            "publisher" => Self::Publisher,
            "version" => Self::Version,
            "size" => Self::Size,
            "installed" => Self::Installed,
            "website" => Self::Website,
            "comment" => Self::Comment,
            "installer" => Self::Installer,
            "scope" => Self::Scope,
            "arch" => Self::Arch,
            "location" => Self::Location,
            "uninstall" => Self::Uninstall,
            "registry_key" => Self::RegistryKey,
            "command" => Self::Command,
            "description" => Self::Description,
            "status" => Self::Status,
            "account" => Self::Account,
            "type" => Self::Type,
            "start" => Self::Start,
            "details" => Self::Details,
            "files" => Self::Files,
            "path" => Self::Path,
            "released" => Self::Released,
            "rule" => Self::Rule,
            "modified" => Self::Modified,
            _ => return None,
        })
    }

    /// Config key of the column, scoped by the table view.
    pub(in crate::gui) fn key(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Id => "id",
            Self::Source => "source",
            Self::Publisher => "publisher",
            Self::Version => "version",
            Self::Size => "size",
            Self::Installed => "installed",
            Self::Website => "website",
            Self::Comment => "comment",
            Self::Installer => "installer",
            Self::Scope => "scope",
            Self::Arch => "arch",
            Self::Location => "location",
            Self::Uninstall => "uninstall",
            Self::RegistryKey => "registry_key",
            Self::Command => "command",
            Self::Description => "description",
            Self::Status => "status",
            Self::Account => "account",
            Self::Type => "type",
            Self::Start => "start",
            Self::Details => "details",
            Self::Files => "files",
            Self::Path => "path",
            Self::Released => "released",
            Self::Rule => "rule",
            Self::Modified => "modified",
        }
    }

    /// Sentence-case label shown in the table header.
    pub(in crate::gui) fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Id => "ID",
            Self::Source => "Source",
            Self::Publisher => "Publisher",
            Self::Version => "Version",
            Self::Size => "Size",
            Self::Installed => "Install date",
            Self::Website => "Website",
            Self::Comment => "Comment",
            Self::Installer => "Installer",
            Self::Scope => "Scope",
            Self::Arch => "Architecture",
            Self::Location => "Location",
            Self::Uninstall => "Uninstall command",
            Self::RegistryKey => "Registry key",
            Self::Command => "Command",
            Self::Description => "Description",
            Self::Status => "Status",
            Self::Account => "Log on as",
            Self::Type => "Type",
            Self::Start => "Start",
            Self::Details => "Details",
            Self::Files => "Files",
            Self::Path => "Path",
            Self::Released => "Released",
            Self::Rule => "Rule",
            Self::Modified => "Modified",
        }
    }

    pub(in crate::gui) fn default_width(self) -> f32 {
        match self {
            Self::Name | Self::Path => 200.0,
            Self::Publisher
            | Self::Location
            | Self::Uninstall
            | Self::RegistryKey
            | Self::Comment
            | Self::Description => 220.0,
            Self::Id => 190.0,
            Self::Version | Self::Size | Self::Start => 84.0,
            Self::Source => 90.0,
            Self::Scope | Self::Type => 104.0,
            Self::Arch | Self::Files => 66.0,
            Self::Website | Self::Installer => 160.0,
            Self::Status | Self::Installed | Self::Released => 100.0,
            Self::Modified => 140.0,
            Self::Account => 130.0,
            Self::Command => 260.0,
            Self::Details => 320.0,
            Self::Rule => 120.0,
        }
    }

    pub(in crate::gui) fn min_width(self) -> f32 {
        match self {
            Self::Name
            | Self::Path
            | Self::Location
            | Self::Uninstall
            | Self::RegistryKey
            | Self::Command
            | Self::Comment
            | Self::Description
            | Self::Account
            | Self::Id
            | Self::Modified => 90.0,
            Self::Publisher | Self::Scope | Self::Type | Self::Installer | Self::Rule => 70.0,
            Self::Website | Self::Status => 80.0,
            Self::Version | Self::Start => 56.0,
            Self::Size | Self::Arch | Self::Files => 52.0,
            Self::Installed | Self::Released => 78.0,
            Self::Details => 100.0,
            Self::Source => 64.0,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn column_keys_roundtrip() {
        use super::Column;
        let all = [
            Column::Name,
            Column::Id,
            Column::Source,
            Column::Publisher,
            Column::Version,
            Column::Size,
            Column::Installed,
            Column::Website,
            Column::Comment,
            Column::Installer,
            Column::Scope,
            Column::Arch,
            Column::Location,
            Column::Uninstall,
            Column::RegistryKey,
            Column::Command,
            Column::Description,
            Column::Status,
            Column::Account,
            Column::Type,
            Column::Start,
            Column::Details,
            Column::Files,
            Column::Path,
            Column::Released,
            Column::Rule,
            Column::Modified,
        ];
        for col in all {
            assert_eq!(Column::from_key(col.key()), Some(col));
        }
        assert_eq!(Column::from_key("unknown"), None);
    }
}

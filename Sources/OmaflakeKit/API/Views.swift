// SPDX-License-Identifier: AGPL-3.0-or-later
import Foundation

// The presentation model (docs/api.md §10, plan B121): what each page shows, as the core builds it
// (crates/omaflake-service/src/views/). A UI draws these and sends the actions they name. Decoded strictly: a field
// the server always sends is required; fields it leaves out when empty or false (`args`, `ask`, `destructive`, …)
// default to empty/false, as the server's `skip_serializing_if` says. The golden models in
// crates/omaflake-service/testdata/api/views/ pin both sides (APIContractTests).

extension KeyedDecodingContainer {
    /// A field the server leaves out when it is empty or false
    func decode<T: Decodable>(_ key: Key, or fallback: T) throws -> T {
        try decodeIfPresent(T.self, forKey: key) ?? fallback
    }
}

// MARK: - Texts (§10.2)

/// A text a user reads: `key` (the English source string of this app, `%@`/`%lld`), the English `text`, and the
/// values its placeholders take. No key: data shown as it is.
public struct ViewText: Decodable, Sendable, Equatable, Hashable {
    public var key: String?
    public var text: String
    public var args: [TextArg]

    public init(verbatim text: String) {
        key = nil
        self.text = text
        args = []
    }

    public init(key: String, args: [TextArg] = [], text: String? = nil) {
        self.key = key
        self.args = args
        self.text = text ?? key
    }

    enum CodingKeys: String, CodingKey { case key, text, args }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        key = try c.decodeIfPresent(String.self, forKey: .key)
        text = try c.decode(String.self, forKey: .text)
        args = try c.decode(.args, or: [])
    }
}

/// A placeholder's value: a whole number (`%lld`), data, a time, a size, a text of its own, or the value asked for a param
public indirect enum TextArg: Decodable, Sendable, Equatable, Hashable {
    case int(Int64)
    case string(String)
    case date(Date)
    case bytes(Int64)
    case param(String)
    case text(ViewText)

    enum Keys: String, CodingKey { case date, bytes, param }

    public init(from decoder: Decoder) throws {
        let single = try decoder.singleValueContainer()
        if let n = try? single.decode(Int64.self) {
            self = .int(n)
        } else if let s = try? single.decode(String.self) {
            self = .string(s)
        } else {
            let c = try decoder.container(keyedBy: Keys.self)
            if c.contains(.date) {
                self = .date(try c.decode(Date.self, forKey: .date))
            } else if c.contains(.bytes) {
                self = .bytes(try c.decode(Int64.self, forKey: .bytes))
            } else if c.contains(.param) {
                self = .param(try c.decode(String.self, forKey: .param))
            } else {
                self = .text(try ViewText(from: decoder))
            }
        }
    }
}

// MARK: - Building blocks (§10.3)

/// A colour role (design tokens)
public enum Tone: String, OpenEnum { case normal, accent, success, warning, danger, special, unknown }

public enum LampState: String, OpenEnum { case on, off, attention, working, unknown }

public struct Lamp: Decodable, Sendable, Equatable {
    public var state: LampState
    public var help: ViewText
}

public struct Badge: Decodable, Sendable, Equatable, Identifiable {
    public var id: String
    public var icon: String
    public var help: ViewText
    public var tone: Tone
    public var label: ViewText?
}

public struct InfoLine: Decodable, Sendable, Equatable {
    public var label: ViewText
    public var value: ViewText
    public var note: ViewText?
    public var tone: Tone?
    public var full: String?
}

public struct Hint: Decodable, Sendable, Equatable {
    public var icon: String
    public var text: ViewText
    public var tone: Tone
    public var action: ViewAction?
    /// Only explains (plan B148): drawn while the help switch is on, in a box of its own
    public var help: Bool
    /// The keys it speaks of, as caps after its text: each key's chords, each a list of caps
    public var keys: [[[String]]]

    enum CodingKeys: String, CodingKey { case icon, text, tone, action, help, keys }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        icon = try c.decode(String.self, forKey: .icon)
        text = try c.decode(ViewText.self, forKey: .text)
        tone = try c.decode(Tone.self, forKey: .tone)
        action = try c.decodeIfPresent(ViewAction.self, forKey: .action)
        help = try c.decodeIfPresent(Bool.self, forKey: .help) ?? false
        keys = try c.decodeIfPresent([[[String]]].self, forKey: .keys) ?? []
    }
}

public struct Confirm: Decodable, Sendable, Equatable {
    public struct Input: Decodable, Sendable, Equatable {
        public var param: String
        public var `default`: String
    }

    public var title: ViewText
    public var text: ViewText
    public var button: ViewText
    public var destructive: Bool
    public var input: Input?
}

public enum AskKind: String, OpenEnum { case text, password, folder, file, path, package, unknown }

/// A value an action asks for before it is sent; it goes into the params at `param` (a dotted path)
public struct Ask: Decodable, Sendable, Equatable {
    public struct Check: Decodable, Sendable, Equatable {
        public var method: String
        public var params: JSONValue
        public var param: String
    }

    public var param: String
    public var kind: AskKind
    public var label: ViewText
    public var prompt: ViewText?
    public var button: ViewText?
    public var `default`: String?
    /// `vm`, `image`, `recipe` (packages), `ipsw` (a file)
    public var accept: String?
    public var multiple: Bool
    public var `repeat`: Bool
    public var check: Check?

    enum CodingKeys: String, CodingKey { case param, kind, label, prompt, button, `default`, accept, multiple, `repeat`, check }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        param = try c.decode(String.self, forKey: .param)
        kind = try c.decode(AskKind.self, forKey: .kind)
        label = try c.decode(ViewText.self, forKey: .label)
        prompt = try c.decodeIfPresent(ViewText.self, forKey: .prompt)
        button = try c.decodeIfPresent(ViewText.self, forKey: .button)
        `default` = try c.decodeIfPresent(String.self, forKey: .default)
        accept = try c.decodeIfPresent(String.self, forKey: .accept)
        multiple = try c.decode(.multiple, or: false)
        `repeat` = try c.decode(.repeat, or: false)
        check = try c.decodeIfPresent(Check.self, forKey: .check)
    }
}

/// What a UI does with a successful answer
public enum Then: String, OpenEnum { case reveal, terminal, back, unknown }

/// Something the user can do: draw `label`/`icon`, grey it out with `reason`, ask `ask` and `confirm`, then send
/// `method` with `params` – a core method or a `ui.*` verb (§10.4)
public struct ViewAction: Decodable, Sendable, Equatable, Identifiable {
    public var id: String
    public var label: ViewText
    /// What a narrow header or toolbar writes instead of `label`
    public var shortLabel: ViewText?
    public var icon: String?
    public var method: String
    public var params: JSONValue
    public var enabled: Bool
    public var reason: ViewText?
    public var help: ViewText?
    public var destructive: Bool
    /// A switch: its state now
    public var on: Bool?
    public var busy: Bool
    public var badge: Int?
    public var ask: [Ask]
    public var confirm: Confirm?
    public var then: Then?
    /// The default action of its row or page (Enter, a double click, a click on a build row), drawn prominent
    public var primary: Bool

    enum CodingKeys: String, CodingKey {
        case id, label, shortLabel, icon, method, params, enabled, reason, help, destructive, on, busy, badge, ask, confirm,
             then, primary
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        label = try c.decode(ViewText.self, forKey: .label)
        shortLabel = try c.decodeIfPresent(ViewText.self, forKey: .shortLabel)
        icon = try c.decodeIfPresent(String.self, forKey: .icon)
        method = try c.decode(String.self, forKey: .method)
        params = try c.decode(JSONValue.self, forKey: .params)
        enabled = try c.decode(Bool.self, forKey: .enabled)
        reason = try c.decodeIfPresent(ViewText.self, forKey: .reason)
        help = try c.decodeIfPresent(ViewText.self, forKey: .help)
        destructive = try c.decode(.destructive, or: false)
        on = try c.decodeIfPresent(Bool.self, forKey: .on)
        busy = try c.decode(.busy, or: false)
        badge = try c.decodeIfPresent(Int.self, forKey: .badge)
        ask = try c.decode(.ask, or: [])
        confirm = try c.decodeIfPresent(Confirm.self, forKey: .confirm)
        then = try c.decodeIfPresent(Then.self, forKey: .then)
        primary = try c.decode(.primary, or: false)
    }
}

extension Array where Element == ViewAction {
    /// The row's or page's default action (`primary`), if it has one
    public var primary: ViewAction? { first(where: \.primary) }
}

/// What the Doctor reports against an action, with the way to it
public struct Blockers: Decodable, Sendable, Equatable {
    public struct Line: Decodable, Sendable, Equatable {
        public var title: ViewText
        public var hint: ViewText
    }

    public var title: ViewText
    public var items: [Line]
    public var action: ViewAction
}

public struct Choice: Decodable, Sendable, Equatable {
    public var value: JSONValue
    public var label: ViewText
    public var icon: String?
}

public struct ViewFilter: Decodable, Sendable, Equatable {
    public enum Kind: String, OpenEnum { case choice, toggle, unknown }

    public struct Group: Decodable, Sendable, Equatable, Identifiable {
        /// The key in `params.filter`
        public var id: String
        public var label: ViewText
        public var kind: Kind
        public var value: JSONValue
        public var options: [Choice]

        enum CodingKeys: String, CodingKey { case id, label, kind, value, options }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            id = try c.decode(String.self, forKey: .id)
            label = try c.decode(ViewText.self, forKey: .label)
            kind = try c.decode(Kind.self, forKey: .kind)
            value = try c.decode(JSONValue.self, forKey: .value)
            options = try c.decode(.options, or: [])
        }
    }

    public var active: Bool
    public var groups: [Group]
}

/// The parts every list page has (flattened into the page's JSON)
public struct ListHead: Decodable, Sendable, Equatable {
    public var title: ViewText
    public var count: Int
    public var of: Int?
    public var filter: ViewFilter?
    public var actions: [ViewAction]
    public var empty: Hint?
    /// The catalog tabs (plan B148): a search, chips, a page at a time
    public var browse: Browse?
}

/// A catalog tab's search (`params.filter.search`), its chips and pages – their actions are `ui.filter` (plan B148)
public struct Browse: Decodable, Sendable, Equatable {
    public struct Tag: Decodable, Sendable, Equatable, Identifiable {
        public var id: String
        public var label: ViewText
        public var count: Int
        public var on: Bool
        public var action: ViewAction
    }

    public var search: String
    public var placeholder: ViewText
    public var tags: [Tag]
    public var pages: Pager
    public var reset: ViewAction?
}

/// Where a list is, a page at a time
public struct Pager: Decodable, Sendable, Equatable {
    public var index: Int
    public var count: Int
    public var text: ViewText
    public var previous: ViewAction?
    public var next: ViewAction?
}

public enum FieldKind: String, OpenEnum { case toggle, text, number, choice, path, info, color, secret, unknown }

/// A form field: on a form page the UI keeps the user's value under `params.values.<valueParam>` of the page (and it
/// lands in the page action's params at `param`); in Settings `set` stores it
public struct Field: Decodable, Sendable, Equatable, Identifiable {
    public struct Setter: Decodable, Sendable, Equatable {
        public var method: String
        public var params: JSONValue
        public var param: String
    }

    public var id: String
    public var kind: FieldKind
    public var label: ViewText
    public var value: JSONValue
    public var help: ViewText?
    public var placeholder: ViewText?
    public var choices: [Choice]
    public var min: Int?
    public var max: Int?
    public var step: Int?
    public var enabled: Bool
    public var reason: ViewText?
    public var error: ViewText?
    public var param: String?
    /// The key under the page's `params.values` the user's value is kept under; nil: not kept
    public var valueParam: String?
    public var set: Setter?
    public var ask: Ask?

    enum CodingKeys: String, CodingKey {
        case id, kind, label, value, help, placeholder, choices, min, max, step, enabled, reason, error, param, valueParam,
             set, ask
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        kind = try c.decode(FieldKind.self, forKey: .kind)
        label = try c.decode(ViewText.self, forKey: .label)
        value = try c.decode(JSONValue.self, forKey: .value)
        help = try c.decodeIfPresent(ViewText.self, forKey: .help)
        placeholder = try c.decodeIfPresent(ViewText.self, forKey: .placeholder)
        choices = try c.decode(.choices, or: [])
        min = try c.decodeIfPresent(Int.self, forKey: .min)
        max = try c.decodeIfPresent(Int.self, forKey: .max)
        step = try c.decodeIfPresent(Int.self, forKey: .step)
        enabled = try c.decode(Bool.self, forKey: .enabled)
        reason = try c.decodeIfPresent(ViewText.self, forKey: .reason)
        error = try c.decodeIfPresent(ViewText.self, forKey: .error)
        param = try c.decodeIfPresent(String.self, forKey: .param)
        valueParam = try c.decodeIfPresent(String.self, forKey: .valueParam)
        set = try c.decodeIfPresent(Setter.self, forKey: .set)
        ask = try c.decodeIfPresent(Ask.self, forKey: .ask)
    }
}

// MARK: - Pages (§10.5)

public struct HomePage: Decodable, Sendable, Equatable {
    public struct Tab: Decodable, Sendable, Equatable, Identifiable {
        public var id: String
        public var label: ViewText
        public var icon: String
        public var badge: TabBadge?
        /// `run` or `workshop` (plan B147)
        public var group: String
    }

    /// What runs, and the workshop where the parts are configured (plan B147)
    public struct TabGroup: Decodable, Sendable, Equatable, Identifiable {
        public var id: String
        public var title: ViewText
        public var icon: String
        /// A tab of it needs attention
        public var attention: Bool
    }

    /// `count`, `working`, `failed`, `dot`
    public struct TabBadge: Decodable, Sendable, Equatable {
        public var kind: String
        public var count: Int?
        public var tone: Tone
        public var help: ViewText
    }

    /// The window's title ("omaflake", data)
    public var title: ViewText
    public var actions: [ViewAction]
    public var tabs: [Tab]
    public var groups: [TabGroup]
    public var firstTab: String
    /// The help switch (plan B148; `on`: explanations shown)
    public var help: ViewAction
}

public struct VmsPage: Decodable, Sendable, Equatable {
    public var head: ListHead
    public var rows: [VmRow]
    public var unreadable: [Hint]

    enum CodingKeys: String, CodingKey { case rows, unreadable }

    public init(from decoder: Decoder) throws {
        head = try ListHead(from: decoder)
        let c = try decoder.container(keyedBy: CodingKeys.self)
        rows = try c.decode([VmRow].self, forKey: .rows)
        unreadable = try c.decode([Hint].self, forKey: .unreadable)
    }
}

public struct VmRow: Decodable, Sendable, Equatable, Identifiable {
    public struct Detail: Decodable, Sendable, Equatable {
        public var switches: [ViewAction]
        public var switchesNote: ViewText?
        /// Settings of the VM drawn as fields (plan B164: `cpus`, `memoryGb`, stored with their `set`); empty from an
        /// older core
        public var fields: [Field]
        public var info: [InfoLine]
        public var actions: [ViewAction]

        enum CodingKeys: String, CodingKey { case switches, switchesNote, fields, info, actions }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            switches = try c.decode([ViewAction].self, forKey: .switches)
            switchesNote = try c.decodeIfPresent(ViewText.self, forKey: .switchesNote)
            // A field this app cannot read is left out, not the whole VM
            fields = ((try? c.decodeIfPresent([Lenient<Field>].self, forKey: .fields)) ?? []).compactMap(\.value)
            info = try c.decode([InfoLine].self, forKey: .info)
            actions = try c.decode([ViewAction].self, forKey: .actions)
        }
    }

    public var id: String { name }
    public var name: String
    public var lamp: Lamp
    public var kind: Badge
    public var badges: [Badge]
    public var subtitle: ViewText
    public var actions: [ViewAction]
    public var detail: Detail
    public var vm: Vm
}

public struct VmPage: Decodable, Sendable, Equatable {
    public var title: ViewText
    public var row: VmRow
}

public struct ImagesPage: Decodable, Sendable, Equatable {
    public var head: ListHead
    public var jobs: [BuildJobRow]
    public var rows: [ImageRow]
    public var unreadable: [Hint]
    /// The macOS bases (on a Mac, plan B137)
    public var bases: BasesSection?

    enum CodingKeys: String, CodingKey { case jobs, rows, unreadable, bases }

    public init(from decoder: Decoder) throws {
        head = try ListHead(from: decoder)
        let c = try decoder.container(keyedBy: CodingKeys.self)
        jobs = try c.decode([BuildJobRow].self, forKey: .jobs)
        rows = try c.decode([ImageRow].self, forKey: .rows)
        unreadable = try c.decode([Hint].self, forKey: .unreadable)
        bases = try c.decodeIfPresent(BasesSection.self, forKey: .bases)
    }
}

public struct BuildJobRow: Decodable, Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String
    public var kind: Badge
    public var state: Job.State
    public var title: ViewText
    public var count: ViewText?
    public var fraction: Double?
    public var actions: [ViewAction]
    public var open: ViewAction
    public var job: Job
}

public struct ImageRow: Decodable, Sendable, Equatable, Identifiable {
    public struct Detail: Decodable, Sendable, Equatable {
        public var info: [InfoLine]
        /// What belongs to it, a line each (a network's VMs, plan B185)
        public var items: [DetailItem]
        /// A button with a list to choose from (a network's "Add VM")
        public var add: ActionMenu?
        public var actions: [ViewAction]

        enum CodingKeys: String, CodingKey { case info, items, add, actions }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            info = try c.decode([InfoLine].self, forKey: .info)
            items = try c.decodeIfPresent([DetailItem].self, forKey: .items) ?? []
            add = try c.decodeIfPresent(ActionMenu.self, forKey: .add)
            actions = try c.decode([ViewAction].self, forKey: .actions)
        }
    }

    public var id: String { name }
    public var name: String
    public var lamp: Lamp
    public var kind: Badge
    public var badges: [Badge]
    public var subtitle: ViewText
    public var usedBy: [String]
    public var actions: [ViewAction]
    public var detail: Detail
    public var image: VmImage
}

/// One thing that belongs to a row, as a line in its detail (plan B185)
public struct DetailItem: Decodable, Sendable, Equatable, Identifiable {
    public var id: String
    public var name: String
    public var icon: String
    public var lamp: Lamp
    public var subtitle: ViewText
    public var badges: [Badge]
    public var actions: [ViewAction]

    enum CodingKeys: String, CodingKey { case id, name, icon, lamp, subtitle, badges, actions }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        name = try c.decode(String.self, forKey: .name)
        icon = try c.decode(String.self, forKey: .icon)
        lamp = try c.decode(Lamp.self, forKey: .lamp)
        subtitle = try c.decode(ViewText.self, forKey: .subtitle)
        badges = try c.decodeIfPresent([Badge].self, forKey: .badges) ?? []
        actions = try c.decode([ViewAction].self, forKey: .actions)
    }
}

/// A button that opens a list; a choice does its action. Empty: `empty` says why (plan B185)
public struct ActionMenu: Decodable, Sendable, Equatable {
    public var label: ViewText
    public var icon: String?
    public var actions: [ViewAction]
    public var empty: ViewText?
}

public struct ImagePage: Decodable, Sendable, Equatable {
    public var title: ViewText
    public var row: ImageRow
}

public struct RecipesPage: Decodable, Sendable, Equatable {
    public struct Updates: Decodable, Sendable, Equatable {
        public struct Row: Decodable, Sendable, Equatable, Identifiable {
            public var id: String
            public var name: String
            public var kind: Badge
            public var source: String
            public var action: ViewAction
        }

        public var title: ViewText
        public var all: ViewAction?
        public var rows: [Row]
        public var note: ViewText
    }

    public var head: ListHead
    public var catalogsLoaded: Bool
    public var loading: Bool
    /// Drawn next to the spinner while `loading`
    public var loadingText: ViewText?
    public var updates: Updates?
    public var suggestion: Hint?
    public var rows: [RecipeRow]
    /// The heading over `offered`
    public var offeredTitle: ViewText?
    public var offered: [OfferedRow]
    public var unreadable: [Hint]
    public var errors: [Hint]
    public var labHidden: Bool
    /// While `labHidden`: the hint with the way to Settings
    public var labHint: Hint?

    enum CodingKeys: String, CodingKey {
        case catalogsLoaded, loading, loadingText, updates, suggestion, rows, offeredTitle, offered, unreadable, errors,
             labHidden, labHint
    }

    public init(from decoder: Decoder) throws {
        head = try ListHead(from: decoder)
        let c = try decoder.container(keyedBy: CodingKeys.self)
        catalogsLoaded = try c.decode(Bool.self, forKey: .catalogsLoaded)
        loading = try c.decode(Bool.self, forKey: .loading)
        loadingText = try c.decodeIfPresent(ViewText.self, forKey: .loadingText)
        updates = try c.decodeIfPresent(Updates.self, forKey: .updates)
        suggestion = try c.decodeIfPresent(Hint.self, forKey: .suggestion)
        rows = try c.decode([RecipeRow].self, forKey: .rows)
        offeredTitle = try c.decodeIfPresent(ViewText.self, forKey: .offeredTitle)
        offered = try c.decode([OfferedRow].self, forKey: .offered)
        unreadable = try c.decode([Hint].self, forKey: .unreadable)
        errors = try c.decode([Hint].self, forKey: .errors)
        labHidden = try c.decode(Bool.self, forKey: .labHidden)
        labHint = try c.decodeIfPresent(Hint.self, forKey: .labHint)
    }
}

/// The Looks tab (plan B141): the looks here and what the sources offer besides
public struct LooksPage: Decodable, Sendable, Equatable {
    public struct Row: Decodable, Sendable, Equatable, Identifiable {
        public var id: String
        public var name: String
        public var lamp: Lamp
        public var subtitle: ViewText
        public var badges: [Badge]
        /// "#RRGGBB" for a strip of its colours; empty for a plain look; nil on a module's row
        public var swatches: [String]?
        public var actions: [ViewAction]
        public var detail: ImageRow.Detail
    }

    public var head: ListHead
    public var catalogsLoaded: Bool
    public var loading: Bool
    public var loadingText: ViewText?
    public var rows: [Row]
    public var offeredTitle: ViewText?
    public var offered: [Row]
    public var unreadable: [Hint]
    public var footer: ViewText

    enum CodingKeys: String, CodingKey {
        case catalogsLoaded, loading, loadingText, rows, offeredTitle, offered, unreadable, footer
    }

    public init(from decoder: Decoder) throws {
        head = try ListHead(from: decoder)
        let c = try decoder.container(keyedBy: CodingKeys.self)
        catalogsLoaded = try c.decode(Bool.self, forKey: .catalogsLoaded)
        loading = try c.decode(Bool.self, forKey: .loading)
        loadingText = try c.decodeIfPresent(ViewText.self, forKey: .loadingText)
        rows = try c.decode([Row].self, forKey: .rows)
        offeredTitle = try c.decodeIfPresent(ViewText.self, forKey: .offeredTitle)
        offered = try c.decode([Row].self, forKey: .offered)
        unreadable = try c.decode([Hint].self, forKey: .unreadable)
        footer = try c.decode(ViewText.self, forKey: .footer)
    }
}

/// `recipeStudio` (plan B147): a recipe of your own put together from the catalog's modules
public struct RecipeStudioPage: Decodable, Sendable, Equatable {
    public struct Module: Decodable, Sendable, Equatable, Identifiable {
        public var reference: String
        public var title: String
        public var description: String
        public var subtitle: ViewText
        public var badges: [Badge]
        public var tags: [String]
        /// In the recipe: the catalog shows a check instead of Add (plan B148)
        public var inside: Bool
        /// Shown when it is opened
        public var details: [InfoLine]
        public var detailActions: [ViewAction]
        public var action: ViewAction
        public var id: String { reference }

        enum CodingKeys: String, CodingKey {
            case reference, title, description, subtitle, badges, tags, inside, details, detailActions, action
        }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            reference = try c.decode(String.self, forKey: .reference)
            title = try c.decode(String.self, forKey: .title)
            description = try c.decode(String.self, forKey: .description)
            subtitle = try c.decode(ViewText.self, forKey: .subtitle)
            badges = try c.decode([Badge].self, forKey: .badges)
            tags = try c.decode([String].self, forKey: .tags)
            inside = try c.decode(Bool.self, forKey: .inside)
            details = try c.decode([InfoLine].self, forKey: .details)
            detailActions = try c.decodeIfPresent([ViewAction].self, forKey: .detailActions) ?? []
            action = try c.decode(ViewAction.self, forKey: .action)
        }
    }

    /// A name suggested while typing (plan B148)
    public struct Suggestion: Decodable, Sendable, Equatable, Identifiable {
        public var reference: String
        public var title: String
        public var subtitle: ViewText
        public var inside: Bool
        public var action: ViewAction?
        public var id: String { reference }
    }

    /// A tag or capability as a chip
    public struct Tag: Decodable, Sendable, Equatable, Identifiable {
        public var id: String
        public var label: ViewText
        public var count: Int
        public var on: Bool
        public var action: ViewAction
    }

    /// The catalog's pages of five
    public struct Pages: Decodable, Sendable, Equatable {
        public var index: Int
        public var count: Int
        public var text: ViewText
        public var previous: ViewAction?
        public var next: ViewAction?
    }

    public struct Catalog: Decodable, Sendable, Equatable {
        public var title: ViewText
        public var count: ViewText
        public var search: Field
        public var suggest: [Suggestion]
        public var tags: [Tag]
        public var rows: [Module]
        public var pages: Pages
        public var empty: ViewText?
        public var reset: ViewAction?
    }

    public struct Recipe: Decodable, Sendable, Equatable {
        public var title: ViewText
        public var rows: [Module]
        public var hints: [Hint]
        public var empty: ViewText?
        public var keys: ViewAction?
    }

    public struct Titles: Decodable, Sendable, Equatable {
        public var about: ViewText
        public var dress: ViewText
        public var vm: ViewText
    }

    /// The key binding sets as a list (plan B153): a later one wins
    public struct Keymaps: Decodable, Sendable, Equatable {
        public struct Row: Decodable, Sendable, Equatable, Identifiable {
            public var reference: String
            public var title: String
            public var subtitle: ViewText
            public var remove: ViewAction
            public var up: ViewAction?
            public var down: ViewAction?
            public var id: String { reference }
        }

        public var title: ViewText
        public var help: ViewText
        public var rows: [Row]
        public var add: [ViewAction]
        public var empty: ViewText?
    }

    public var title: ViewText
    public var id: String?
    public var intro: ViewText
    public var about: [Field]
    public var catalog: Catalog
    public var recipe: Recipe
    public var dress: [Field]
    public var keymaps: Keymaps
    public var vm: [Field]
    public var titles: Titles
    public var actions: [ViewAction]

    /// Every field whose value the page keeps
    public var fields: [Field] { about + [catalog.search] + dress + vm }
}

/// `lookStudio` (plan B150): a look of your own – its fields, a section each for colours and the rest, a preview
public struct LookStudioPage: Decodable, Sendable, Equatable {
    public struct Section: Decodable, Sendable, Equatable, Identifiable {
        public var id: String
        public var title: ViewText
        public var help: ViewText
        public var fields: [Field]
    }

    /// The look's colours now, "#rrggbb" each
    public struct Preview: Decodable, Sendable, Equatable {
        public var background: String
        public var surface: String
        public var selection: String
        public var text: String
        public var subtext: String
        public var muted: String
        public var accent: String
        public var urgent: String
        public var normal: [String]
        public var bright: [String]
        public var border: [String]
        public var inactiveBorder: String
        public var clock: String
    }

    public var title: ViewText
    public var id: String?
    public var intro: ViewText
    public var about: [Field]
    public var sections: [Section]
    public var preview: Preview?
    public var hints: [Hint]
    public var actions: [ViewAction]

    /// Every field whose value the page keeps
    public var fields: [Field] { about + sections.flatMap(\.fields) }
}

/// `keymapStudio` (plan B147): a key binding set of your own, one module at a time by mode
public struct KeymapStudioPage: Decodable, Sendable, Equatable {
    /// A module of the platform with keys: in the set (`on`) or to add (plan B148)
    public struct ModuleChip: Decodable, Sendable, Equatable, Identifiable {
        public var reference: String
        public var title: String
        public var on: Bool
        public var action: ViewAction
        public var id: String { reference }
    }

    /// A module the set covers: its keys by mode
    public struct Card: Decodable, Sendable, Equatable, Identifiable {
        public var reference: String
        public var title: String
        public var count: ViewText
        public var changed: Int
        public var conflicts: Int
        public var open: Bool
        public var groups: [Group]
        public var id: String { reference }
    }

    public struct Group: Decodable, Sendable, Equatable {
        public var title: ViewText
        public var start: Bool
        /// The way there: each step's key as chords of caps
        public var way: [[[String]]]
        public var open: Bool
        public var rows: [Row]
    }

    /// One action, read only: its caps, where it leads, Change … and Undo
    public struct Row: Decodable, Sendable, Equatable {
        public var action: String
        public var title: ViewText
        public var caps: [[[String]]]
        public var after: ViewText?
        public var backToStart: Bool
        public var changed: Bool
        public var conflict: ViewText?
        public var does: String?
        public var own: Bool
        public var edit: ViewAction?
        public var reset: ViewAction?
    }

    public struct KeyChoice: Decodable, Sendable, Equatable, Identifiable {
        public var value: String
        public var label: String
        public var id: String { value }
    }

    public struct KeyChoiceGroup: Decodable, Sendable, Equatable {
        public var title: ViewText
        public var keys: [KeyChoice]
    }

    /// The key editor (plan B148): one action's keys and the mode afterwards, in a sheet of its own
    public struct Editor: Decodable, Sendable, Equatable {
        public var module: String
        public var action: String
        public var title: ViewText
        public var context: ViewText
        public var way: [[[String]]]
        /// The keys so far as written ("Ctrl+g"): `values.draft`
        public var keys: [String]
        public var caps: [[[String]]]
        public var remove: [ViewAction]
        public var text: Field
        public var modifiers: [KeyChoice]
        public var keyGroups: [KeyChoiceGroup]
        public var sequences: Bool
        public var after: Field?
        public var conflicts: [Hint]
        public var ownCaps: [[[String]]]
        public var does: String?
        public var `default`: ViewAction
        public var cancel: ViewAction
        public var apply: ViewAction
    }

    public var title: ViewText
    public var id: String?
    public var intro: ViewText
    public var about: [Field]
    public var modules: [ModuleChip]
    public var search: Field
    public var hints: [Hint]
    public var cards: [Card]
    public var changed: ViewText
    public var editor: Editor?
    public var actions: [ViewAction]

    /// Every field whose value the page keeps
    public var fields: [Field] { about + [search] + (editor.map { [$0.text] + ($0.after.map { [$0] } ?? []) } ?? []) }
}

/// `keys` (plan B147): a recipe's keys – of an image or a VM through its recipe – by module and mode
public struct KeysPage: Decodable, Sendable, Equatable {
    public struct Module: Decodable, Sendable, Equatable, Identifiable {
        public var reference: String
        public var title: String
        public var groups: [Group]
        public var id: String { reference }
    }

    /// A mode's keys (or those without a mode) with the way there from the start mode
    public struct Group: Decodable, Sendable, Equatable {
        public var mode: String?
        public var title: ViewText
        public var start: Bool
        public var way: [Step]
        public var rows: [Row]
    }

    public struct Step: Decodable, Sendable, Equatable {
        /// The key's chords, each a list of caps
        public var caps: [[String]]
        public var mode: ViewText
    }

    public struct Row: Decodable, Sendable, Equatable {
        public var action: String
        public var keys: [String]
        /// Each key's chords, each a list of caps
        public var caps: [[[String]]]
        public var title: ViewText
        public var after: ViewText?
        public var backToStart: Bool
        public var switches: Bool
        public var does: String?
        public var from: String?
        public var own: Bool
    }

    public var title: ViewText
    public var subtitle: ViewText
    public var intro: ViewText
    public var notes: [Hint]
    public var modules: [Module]
    public var keymaps: [String]
    public var search: ViewText
}

public struct RecipeRow: Decodable, Sendable, Equatable, Identifiable {
    public struct Detail: Decodable, Sendable, Equatable {
        public var description: String?
        public var info: [InfoLine]
        /// What is missing or wrong (plan B142); its keys are on the keys page (plan B147)
        public var notes: [Hint]?
        public var versions: [VersionRow]
        public var actions: [ViewAction]
    }

    public var id: String
    public var line: String
    public var name: String
    public var lamp: Lamp
    public var kind: Badge
    /// Its author when not omaflake, its distinction
    public var secondary: [String]
    public var badges: [Badge]
    public var tags: [String]
    public var actions: [ViewAction]
    public var detail: Detail
    public var recipe: Recipe
}

public struct VersionRow: Decodable, Sendable, Equatable, Identifiable {
    public var id: String
    public var words: String
    public var state: ViewText
    public var actions: [ViewAction]
    public var version: Recipe.Version
}

public struct OfferedRow: Decodable, Sendable, Equatable, Identifiable {
    public struct Detail: Decodable, Sendable, Equatable {
        public var description: String
        public var info: [InfoLine]
        public var warning: ViewText?
    }

    public var id: String
    public var name: String
    public var author: String
    public var lamp: Lamp
    public var kind: Badge
    public var badges: [Badge]
    public var tags: [String]
    public var actions: [ViewAction]
    public var detail: Detail
    public var recipe: CatalogRecipe
}

public struct FormSection: Decodable, Sendable, Equatable {
    public var title: ViewText?
    public var fields: [Field]
}

public struct NewVmPage: Decodable, Sendable, Equatable {
    public var title: ViewText
    public var image: String
    public var recipe: String
    public var kind: Badge
    public var subtitle: ViewText
    public var description: String?
    public var lab: Bool
    public var blockers: Blockers?
    public var sections: [FormSection]
    public var warnings: [ViewText]
    public var valid: Bool
    public var actions: [ViewAction]
}

public enum BuildState: String, OpenEnum { case idle, queued, checking, running, finished, failed, cancelled, unknown }

public struct BuildPage: Decodable, Sendable, Equatable {
    public struct Progress: Decodable, Sendable, Equatable {
        public var step: ViewText
        public var title: ViewText
        public var count: ViewText?
        public var fraction: Double
        public var started: Date?
        public var lastOutput: Date?
        /// Seconds without output after which the quiet time turns orange
        public var quietWarning: Int
        public var quietHelp: ViewText
    }

    public struct Outcome: Decodable, Sendable, Equatable {
        public var state: BuildState
        public var icon: String
        public var tone: Tone
        public var title: ViewText
        public var detail: ViewText?
        public var action: ViewAction?
    }

    public var title: ViewText
    public var recipe: String
    public var name: String
    public var kind: Badge
    public var badges: [Badge]
    public var description: String?
    public var state: BuildState
    public var actions: [ViewAction]
    public var blockers: Blockers?
    public var macBase: Hint?
    /// What the recipe is made of and what is wrong (plan B142)
    public var notes: [Hint]?
    public var status: ViewText?
    public var progress: Progress?
    public var outcome: Outcome?
    public var newest: ViewText?
    public var log: LogRef?
    public var job: Job?
    /// The credential and look of the image (plan B137); nil while a build runs
    public var fields: [Field]?
}

/// The Credentials page (plan B137): who you are in a guest, one row per credential, "New Credential …"
public struct CredentialsPage: Decodable, Sendable, Equatable {
    public struct Row: Decodable, Sendable, Equatable, Identifiable {
        public var id: String
        public var name: String
        public var lamp: Lamp
        public var subtitle: ViewText
        public var badges: [Badge]
        public var usedBy: [String]
        /// The quick action: Copy Password
        public var actions: [ViewAction]
        public var detail: ImageRow.Detail
    }

    public var title: ViewText
    public var intro: ViewText
    public var rows: [Row]
    public var add: ViewAction
    public var footer: ViewText
}

/// The Networks tab (plan B170, spec §11.12): the list in the credentials' shape and the graph of who is connected to
/// what
public struct NetworksPage: Decodable, Sendable, Equatable {
    public var list: CredentialsPage
    public var graph: NetworkGraph

    enum Key: String, CodingKey { case graph }

    public init(from decoder: Decoder) throws {
        list = try CredentialsPage(from: decoder)
        graph = try decoder.container(keyedBy: Key.self).decode(NetworkGraph.self, forKey: .graph)
    }
}

/// The host, every network and every VM, and how they are connected (plan B170)
public struct NetworkGraph: Decodable, Sendable, Equatable {
    public struct Network: Decodable, Sendable, Equatable, Identifiable {
        public var id: String
        public var label: String
        public var subnet: String
        public var running: Bool
    }

    public struct Vm: Decodable, Sendable, Equatable, Identifiable {
        public var id: String
        public var label: String
        /// nixos, macos (unknown: a member whose VM is gone)
        public var kind: String
        public var running: Bool
    }

    /// A VM's connection: to a network's id, or "host" for its own NAT
    public struct Link: Decodable, Sendable, Equatable {
        public var vm: String
        public var to: String
        /// network, nat
        public var kind: String
        public var label: ViewText
        public var active: Bool
        public var bytes: Int64?
    }

    public struct Flow: Decodable, Sendable, Equatable {
        public var network: String
        public var from: String
        public var to: String
        public var bytes: Int64
    }

    public var host: ViewText
    public var networks: [Network]
    public var vms: [Vm]
    public var links: [Link]
    public var flows: [Flow]
}

/// One credential's form (plan B137): new, or to edit – only the name while images use it
public struct CredentialPage: Decodable, Sendable, Equatable {
    public var title: ViewText
    public var id: String?
    public var intro: ViewText
    public var fields: [Field]
    public var locked: ViewText?
    public var actions: [ViewAction]
}

/// The macOS bases on the images page (plan B137)
public struct BasesSection: Decodable, Sendable, Equatable {
    public struct Row: Decodable, Sendable, Equatable, Identifiable {
        public var id: String { name }
        public var name: String
        public var lamp: Lamp
        public var subtitle: ViewText
        public var badges: [Badge]
        public var actions: [ViewAction]
    }

    public var title: ViewText
    public var rows: [Row]
    public var empty: Hint?
    /// The base being created (IPSW download, then install): its progress; a click opens its page
    public var job: BuildJobRow?
    /// Shown only without `empty` – the hint has it then
    public var create: ViewAction
    public var footer: ViewText
}

/// Where a job's log is: `jobs.log {id: job, from}` reads what is kept, then `job.log` brings new lines
public struct LogRef: Decodable, Sendable, Equatable {
    public var job: String
    /// The first line `jobs.log` keeps
    public var from: Int
    public var lines: Int
    public var note: ViewText?
    public var file: String?
    public var full: ViewAction?
}

public struct Download: Decodable, Sendable, Equatable {
    public var done: Int64
    public var of: Int64
    public var text: ViewText
}

public struct DoctorPage: Decodable, Sendable, Equatable {
    public struct UpdateLine: Decodable, Sendable, Equatable {
        public var label: ViewText
        public var text: ViewText
        public var tone: Tone
        public var busy: Bool
        public var actions: [ViewAction]
    }

    public struct Section: Decodable, Sendable, Equatable, Identifiable {
        public var id: String
        public var title: ViewText
        public var items: [Item]
    }

    public struct Item: Decodable, Sendable, Equatable, Identifiable {
        public var id: String { item.rawValue }
        public var item: Prerequisite.Item
        public var status: Prerequisite.Status
        public var title: ViewText
        public var detail: ViewText?
        public var hint: ViewText?
        public var expandable: Bool
        public var expanded: Bool
        public var busy: Bool
        public var task: ViewText?
        public var download: Download?
        public var actions: [ViewAction]
        public var prerequisite: Prerequisite
    }

    public var title: ViewText
    public var versions: [InfoLine]
    public var update: UpdateLine
    public var intro: ViewText
    public var checking: Bool
    public var checked: Date?
    public var actions: [ViewAction]
    public var sections: [Section]
    public var issues: Int
}

public enum DiagnosticsState: String, OpenEnum { case idle, running, finished, failed, unknown }

/// A running VM's diagnosis (plan B162, api.md "diagnostics"): one row per check, Run Again / Copy Log / Show Log
/// File, and the job's log as the build page has it. Decoded tolerantly: the fields the core may leave out are optional.
public struct DiagnosticsPage: Decodable, Sendable, Equatable {
    public enum Status: String, OpenEnum { case pending, running, pass, fail, confirm, skipped, unknown }

    public struct Check: Decodable, Sendable, Equatable, Identifiable {
        public var id: String
        public var title: ViewText
        public var icon: String?
        public var status: Status
        public var detail: ViewText?
        public var hint: ViewText?
        /// Heard It / Not Heard (sound, microphone), Add omaflake's Key … (ssh on a macOS VM)
        public var actions: [ViewAction]

        enum CodingKeys: String, CodingKey { case id, title, icon, status, detail, hint, actions }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            id = try c.decode(String.self, forKey: .id)
            title = try c.decode(ViewText.self, forKey: .title)
            icon = try c.decodeIfPresent(String.self, forKey: .icon)
            status = try c.decode(.status, or: .unknown)
            detail = try c.decodeIfPresent(ViewText.self, forKey: .detail)
            hint = try c.decodeIfPresent(ViewText.self, forKey: .hint)
            actions = try c.decode(.actions, or: [])
        }
    }

    public var title: ViewText
    public var subtitle: ViewText?
    public var state: DiagnosticsState
    public var checked: Date?
    public var intro: ViewText?
    public var checks: [Check]
    /// run (Run Again / Running …), copy (Copy Log), reveal (Show Log File)
    public var actions: [ViewAction]
    public var log: LogRef?
    /// The log file, `<data>/logs/diagnostics-<vm>-<time>.log`
    public var file: String?

    enum CodingKeys: String, CodingKey { case title, subtitle, state, checked, intro, checks, actions, log, file }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        title = try c.decode(ViewText.self, forKey: .title)
        subtitle = try c.decodeIfPresent(ViewText.self, forKey: .subtitle)
        state = try c.decode(.state, or: .unknown)
        checked = try c.decodeIfPresent(Date.self, forKey: .checked)
        intro = try c.decodeIfPresent(ViewText.self, forKey: .intro)
        checks = try c.decode(.checks, or: [])
        actions = try c.decode(.actions, or: [])
        log = try c.decodeIfPresent(LogRef.self, forKey: .log)
        file = try c.decodeIfPresent(String.self, forKey: .file)
    }
}

public struct MacBasePage: Decodable, Sendable, Equatable {
    public struct IpswLine: Decodable, Sendable, Equatable {
        public var label: ViewText
        public var text: ViewText
        public var download: Download?
        public var actions: [ViewAction]
    }

    /// One macOS base (plan B166): one per macOS build and credential
    public struct Base: Decodable, Sendable, Equatable, Identifiable {
        public var id: String { name }
        /// "mac-base-26A434", "mac-base-26A434-work"
        public var name: String
        public var build: String?
        public var version: String?
        /// The name of the credential it was made with
        public var credential: ViewText?
        /// The guest user
        public var user: String?
        public var created: Date?
        /// It knows omaflake's own SSH key (plan B160); false: its builds need the user's key in the ssh-agent
        public var ownKey: Bool
        /// Why to look at it: made before omaflake's own key, not installed completely, no credential
        public var hint: Hint?
        /// recreate, remove
        public var actions: [ViewAction]

        enum CodingKeys: String, CodingKey { case name, build, version, credential, user, created, ownKey, hint, actions }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            name = try c.decode(String.self, forKey: .name)
            build = try c.decodeLenientString(.build)
            version = try c.decodeLenientString(.version)
            credential = try c.decodeLenientText(.credential)
            user = try c.decodeLenientString(.user)
            created = try? c.decodeIfPresent(Date.self, forKey: .created)
            ownKey = try c.decode(.ownKey, or: true)
            hint = try? c.decodeIfPresent(Hint.self, forKey: .hint)
            actions = try c.decode(.actions, or: [])
        }
    }

    public var title: ViewText
    public var intro: ViewText
    public var base: Hint?
    /// Every base, newest first (plan B166); empty from a core before that
    public var bases: [Base]
    public var ipsw: IpswLine
    public var fields: [Field]
    public var installing: Bool
    public var actions: [ViewAction]
    /// The latest base creation's job log
    public var log: LogRef?

    enum CodingKeys: String, CodingKey { case title, intro, base, bases, ipsw, fields, installing, actions, log }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        title = try c.decode(ViewText.self, forKey: .title)
        intro = try c.decode(ViewText.self, forKey: .intro)
        base = try c.decodeIfPresent(Hint.self, forKey: .base)
        bases = try c.decode(.bases, or: [])
        ipsw = try c.decode(IpswLine.self, forKey: .ipsw)
        fields = try c.decode([Field].self, forKey: .fields)
        installing = try c.decode(Bool.self, forKey: .installing)
        actions = try c.decode([ViewAction].self, forKey: .actions)
        log = try c.decodeIfPresent(LogRef.self, forKey: .log)
    }
}

/// An element that is skipped (nil) when it does not decode
struct Lenient<T: Decodable>: Decodable {
    let value: T?
    init(from decoder: Decoder) throws { value = try? T(from: decoder) }
}

extension KeyedDecodingContainer {
    /// A text the core may send as a plain string or as a view text
    func decodeLenientText(_ key: Key) throws -> ViewText? {
        if let text = try? decodeIfPresent(ViewText.self, forKey: key) { return text }
        return try decodeLenientString(key).map(ViewText.init(verbatim:))
    }

    /// A value shown as it is: a string, or a number written as one
    func decodeLenientString(_ key: Key) throws -> String? {
        if let s = try? decodeIfPresent(String.self, forKey: key) { return s }
        if let n = try? decodeIfPresent(Int64.self, forKey: key) { return String(n) }
        if let t = try? decodeIfPresent(ViewText.self, forKey: key) { return t.text }
        return nil
    }
}

public struct SettingsPage: Decodable, Sendable, Equatable {
    public struct Section: Decodable, Sendable, Equatable {
        public var title: ViewText
        public var fields: [Field]
        public var footer: ViewText?
    }

    public struct Sources: Decodable, Sendable, Equatable {
        public struct Row: Decodable, Sendable, Equatable, Identifiable {
            public var id: String
            public var name: String
            public var icon: String
            public var badges: [Badge]
            public var subtitle: ViewText
            public var actions: [ViewAction]
            public var source: Source
        }

        public var title: ViewText
        public var rows: [Row]
        public var add: Section
        public var addAction: ViewAction
        public var footer: ViewText
        /// A catalog of one's own (plan B216): folder, author, name and "Create Catalog"
        public var newCatalog: Section?
        public var newCatalogAction: ViewAction?
    }

    public struct DataFolder: Decodable, Sendable, Equatable {
        public var title: ViewText
        public var location: String
        public var isDefault: Bool
        public var moving: Bool
        public var actions: [ViewAction]
        public var note: ViewText
    }

    /// Settings → GitHub (plan B212)
    public struct Github: Decodable, Sendable, Equatable {
        public var title: ViewText
        public var lines: [ViewText]
        public var code: String?
        public var actions: [ViewAction]
        public var note: ViewText
    }

    public var title: ViewText
    public var general: Section
    public var guest: Section
    public var dataFolder: DataFolder
    public var github: Github?
}

/// `sources` (plan B147): the recipe sources, a tab of the catalog
public struct SourcesPage: Decodable, Sendable, Equatable {
    public var title: ViewText
    public var sources: SettingsPage.Sources
}

public struct ActivityPage: Decodable, Sendable, Equatable {
    public struct Entry: Decodable, Sendable, Equatable, Identifiable {
        public var id: Int
        public var time: Date
        public var level: ServerEvent.Level
        public var text: ViewText
        public var notification: Notification?
    }

    /// What a system notification says
    public struct Notification: Decodable, Sendable, Equatable {
        public var title: ViewText
        public var body: ViewText
    }

    public var head: ListHead
    public var entries: [Entry]
    /// Notifications are on (Settings)
    public var notifications: Bool

    enum CodingKeys: String, CodingKey { case entries, notifications }

    public init(from decoder: Decoder) throws {
        head = try ListHead(from: decoder)
        let c = try decoder.container(keyedBy: CodingKeys.self)
        entries = try c.decode([Entry].self, forKey: .entries)
        notifications = try c.decode(Bool.self, forKey: .notifications)
    }
}

/// The import step (§10.4): run `action` (asking its `confirm`) or show `reason`
public struct ImportPage: Decodable, Sendable, Equatable {
    /// The dialog's title
    public var title: ViewText
    public var path: String
    public var name: String
    public var kind: PackageInspection.Kind
    public var valid: Bool
    public var reason: ViewText?
    public var action: ViewAction?
    public var inspection: PackageInspection
}

// MARK: - Getting and following pages (§10.1)

/// A page and its params, as `views.get` and `views.subscribe` take them
public struct PageRef: Codable, Sendable, Hashable {
    public var page: String
    public var params: JSONValue?

    public init(_ page: String, _ params: JSONValue? = .object([:])) {
        self.page = page
        self.params = params
    }

    enum CodingKeys: String, CodingKey { case page, params }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(page, forKey: .page)
        try c.encodeIfPresent(params, forKey: .params)
    }

    /// The params as the server echoes them (`{}` when none)
    public var echoed: JSONValue { params ?? .object([:]) }
}

public struct ViewError: Decodable, Sendable, Equatable {
    public var message: String
    public var kind: String?
    /// The message as a text when it has a key (api.md §3)
    public var text: ViewText?
}

/// A page's model, by the page it is
public enum PageModel: Sendable, Equatable {
    case home(HomePage), vms(VmsPage), vm(VmPage), images(ImagesPage), image(ImagePage), recipes(RecipesPage)
    case newVm(NewVmPage), build(BuildPage), doctor(DoctorPage), diagnostics(DiagnosticsPage), macBase(MacBasePage), settings(SettingsPage)
    case activity(ActivityPage), importStep(ImportPage), credentials(CredentialsPage), credential(CredentialPage)
    case looks(LooksPage), keys(KeysPage), studio(RecipeStudioPage), keymapStudio(KeymapStudioPage), lookStudio(LookStudioPage), sources(SourcesPage)
    /// Networks between VMs (plan B170)
    case networks(NetworksPage)
    /// The page could not be built
    case error(ViewError)
    /// A page this client does not know
    case unknown(String)

    enum ErrorKey: String, CodingKey { case error }

    public init(page: String, from decoder: Decoder) throws {
        if let c = try? decoder.container(keyedBy: ErrorKey.self), c.contains(.error) {
            self = .error(try c.decode(ViewError.self, forKey: .error))
            return
        }
        switch page {
        case "home": self = .home(try HomePage(from: decoder))
        case "vms": self = .vms(try VmsPage(from: decoder))
        case "vm": self = .vm(try VmPage(from: decoder))
        case "images": self = .images(try ImagesPage(from: decoder))
        case "image": self = .image(try ImagePage(from: decoder))
        case "recipes": self = .recipes(try RecipesPage(from: decoder))
        case "newVm": self = .newVm(try NewVmPage(from: decoder))
        case "build": self = .build(try BuildPage(from: decoder))
        case "doctor": self = .doctor(try DoctorPage(from: decoder))
        case "diagnostics": self = .diagnostics(try DiagnosticsPage(from: decoder))
        case "macBase": self = .macBase(try MacBasePage(from: decoder))
        case "settings": self = .settings(try SettingsPage(from: decoder))
        // The catalog (plan B147): the sources, the recipes they offer (the recipes' shape), key bindings (the looks')
        case "sources": self = .sources(try SourcesPage(from: decoder))
        case "recipeCatalog": self = .recipes(try RecipesPage(from: decoder))
        case "keymaps": self = .looks(try LooksPage(from: decoder))
        case "credentials": self = .credentials(try CredentialsPage(from: decoder))
        case "credential": self = .credential(try CredentialPage(from: decoder))
        // Locales (plan B141): the same page and form as credentials
        case "locales": self = .credentials(try CredentialsPage(from: decoder))
        case "locale": self = .credential(try CredentialPage(from: decoder))
        // Plan B142: profiles as credentials, the recipe editor as a credential's form, modules as looks
        case "profiles": self = .credentials(try CredentialsPage(from: decoder))
        case "profile": self = .credential(try CredentialPage(from: decoder))
        // Networks between VMs (plan B170): the credentials' list with a graph; the forms as a credential's
        case "networks": self = .networks(try NetworksPage(from: decoder))
        case "network", "networkMember", "tunnel": self = .credential(try CredentialPage(from: decoder))
        // Volumes (plan B187): the credentials' list and form
        case "volumes": self = .credentials(try CredentialsPage(from: decoder))
        case "volume", "volumeMount": self = .credential(try CredentialPage(from: decoder))
        // A VM's module settings (plan B206): a credential form's shape
        case "vmSettings": self = .credential(try CredentialPage(from: decoder))
        // The first start's questions (plan B144): a credential form's shape
        case "welcome": self = .credential(try CredentialPage(from: decoder))
        case "recipeStudio": self = .studio(try RecipeStudioPage(from: decoder))
        case "keymapStudio": self = .keymapStudio(try KeymapStudioPage(from: decoder))
        case "lookStudio": self = .lookStudio(try LookStudioPage(from: decoder))
        case "modules": self = .looks(try LooksPage(from: decoder))
        // The credential of a macOS base from before bases kept theirs: the same form (plan B139)
        case "baseCredential": self = .credential(try CredentialPage(from: decoder))
        case "activity": self = .activity(try ActivityPage(from: decoder))
        case "looks": self = .looks(try LooksPage(from: decoder))
        case "import": self = .importStep(try ImportPage(from: decoder))
        case "keys": self = .keys(try KeysPage(from: decoder))
        default: self = .unknown(page)
        }
    }

    /// A page's model from its JSON
    public static func decode(page: String, from data: Data) throws -> PageModel {
        let decoder = JSONDecoder.api
        decoder.userInfo[.viewPage] = page
        return try decoder.decode(Box.self, from: data).model
    }

    struct Box: Decodable {
        let model: PageModel
        init(from decoder: Decoder) throws {
            model = try PageModel(page: decoder.userInfo[.viewPage] as? String ?? "", from: decoder)
        }
    }
}

extension CodingUserInfoKey {
    static let viewPage = CodingUserInfoKey(rawValue: "app.omaflake.viewPage")!
}

/// `view.changed` params
struct ViewChanged: Decodable {
    let page: String
    let params: JSONValue
    let model: PageModel

    enum CodingKeys: String, CodingKey { case page, params, model }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        page = try c.decode(String.self, forKey: .page)
        params = try c.decode(JSONValue.self, forKey: .params)
        model = try PageModel(page: page, from: c.superDecoder(forKey: .model))
    }
}

// MARK: - Params

extension JSONValue {
    /// Sets `value` at the dotted `path` (an object; objects are created on the way) – where an asked value or a
    /// form field goes in an action's params (§10.3)
    public mutating func set(_ value: JSONValue, at path: String) {
        let parts = path.split(separator: ".").map(String.init)
        guard let first = parts.first else { return }
        var object: [String: JSONValue]
        if case .object(let o) = self { object = o } else { object = [:] }
        if parts.count == 1 {
            object[first] = value
        } else {
            var inner = object[first] ?? .object([:])
            inner.set(value, at: parts.dropFirst().joined(separator: "."))
            object[first] = inner
        }
        self = .object(object)
    }

    public var double: Double? { if case .number(let n) = self { return n }; return nil }
    public var isNull: Bool { self == .null }
}

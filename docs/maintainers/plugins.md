# Plugins

A plugin adds to the Agenthail app while it runs: a page, commands, or its own drawing of a built-in page. It is a folder in
`~/.agenthail/plugins/<name>/`, named in lowercase letters, digits and dashes. Extensions (extensions.md) are something else:
they run on a server and show web pages.

```
plugin.json   {"title": "Right now", "page": true, "replaces": null, "commands": [{"name": "first", "title": "Open the first", "keys": "alt+mod+n"}]}
ui.tsx        export function render() { return <text>Hello</text>; }
              export function first() { ... }     one for each command
```

Saving a file loads the plugin again within a second or so. A version that doesn't build or start leaves the last one running
and says why. To keep something across versions, export `saveHotState()` and `loadHotState(state)`; one that throws from either
isn't taken in.

Settings, under General, lists plugins with what each does and may do, and turns them on and off. `off.json` beside the
folders keeps which are off. For one that runs it tells of the running version, and says when newer files couldn't be loaded.

`replaces` names a built-in page: `home`, `chats` or `apps`. The app draws its own again when the plugin goes, breaks, or
returns `null`, and always on a phone or tablet, where a
plugin's page doesn't make room for the keyboard yet. The command's keys are used only while nothing else has them.

## What it can use

`@rune/ui` to draw, and `@agenthail/api` (`bake/app/src/plugins/api.d.ts`) for what it reads and does. There are no files, no
network, no timers and no `onHover`; `hover` and `revealOnHover` show what the pointer is over. `open` and `run` work only
straight from a press or a command, not from a drag.

`@rune/ui` has `row`, `col`, `box`, `spacer`, `text`, `rich` and `virtualList`. Their props are in the README of Rune's
`rune-psychoscript`, under "In JavaScript": `mono`, `help` for a tooltip, `label` and `role` for screen readers, `focusable`, and
the rest. Most of them work on the app's own pieces below too, so an `input` can have a `w`, `px` or `py`.

`app.chats` leaves out archived chats. A plugin's own variables are the same in every pane its page is in; what's typed, and
what's measured, is each pane's own.

`send(chat, words)` sends a message as the person who pressed. A plugin that does says so, for whoever adds it to see:
`"can": ["send"]` in `plugin.json`. Everything a press, a submit or a command asks for before
its code returns is done together, or none of it if the code fails or a message can't be sent. What it asks for later, such as
after an `await`, isn't done, and an `async` function can't ask for anything or be an `onSubmit`: it could still fail once a
message had gone.

## The app's own pieces

These look and work as they do everywhere else in the app:

| | |
|---|---|
| `<text type="page\|title\|strong\|body\|meta">` | A text style of the app's. Any `size` follows the text size a person chose; `scaled(n)` does the same for heights. |
| `<button label icon small onPress />` | `quiet` gives it a flat fill in place of the usual raised look. `plain` gives it none until the pointer is over it. |
| `<select name label options value onChoose />` | A menu to pick one from. `options` are `{ value, label }`, 500 at most, and `onChoose` gets `e.value`. The app keeps whether it's open. Not in a `virtualList`'s row. |
| `<segments name label options value onChoose />` | The same, side by side, for 12 at most. |
| `<icon name size color />`, `<avatar name />` | An unknown icon name says which there are. |
| `<need id />` | The card for one of `app.needs.list`, with its answers. The plugin says where it goes; it can't read what's picked or answer. Once a page, and not in a `virtualList`'s row. |
| `<chat id depth />` | The row for a chat in `chats.list()`, with its marks, menu and tabs. Any other id draws nothing. |
| `<measured name>…</measured>` | `height(name)` is how tall it was, for a page that shows only what fits. |

In both, `label` says what's being picked. A `value` that isn't among the options picks none, a `select` with no options can't
be opened, and `segments` with none draw nothing. Of options with the same value the first is kept, and a long label is cut short.

`show(key)` scrolls the page to an element of its own.

`bake/plugins/home` is Home made of these. It draws the same page as the app's own, and the app's tests for Home run on both.

## Text boxes

```tsx
<input name="say" placeholder="Say something" onSubmit={(e) => send(chat.id, e.text)} />
```

Every `input` needs a `name` of its own on the page. `typed("say")` is what's in it while drawing, for a list that narrows as a
person types. Return hands the words to `onSubmit` and empties the box. If that code fails or a message can't be sent, nothing
goes, the words stay and a person is told why. `lines` lets it hold more than one
line. What's typed outlives a new version of the plugin, but not the pane. An input can't be in a `virtualList`'s row.

`icon` puts one before the words. `searches="chats"` makes it the search box of `chats.list()`, so Find chat puts the cursor in it. It
has no `onSubmit`, and its words are `chats.list().query.search` rather than `typed`.

## Chats

A page that `replaces` `chats` reads the list with `chats.list()` and changes it with `chats.narrow`, `chats.unfold` and
`chats.load`. The app does the reading, and keeps the filters, so commands that open Chats narrowed work as they do without the
plugin, and the app's page has the same filters if the plugin goes. `bake/plugins/chats` is Chats made this way.

## Layout

A page is laid out like a web page: in an area as large as the pane, that scrolls when the page is taller. Nothing the plugin
made is changed, so an element with `h="full"` is exactly as tall as the pane, and clips what doesn't fit unless it has
`scrollY`.

A `virtualList` that scrolls and has no height or `maxH` of its own is as tall as its rows, up to the height of the pane. To
keep one in view with a title or a footer, make the page `h="full"`: a list directly in it gives up the room they need.

```tsx
<col h="full">
  <text>Title</text>
  <virtualList key="rows" count={n} estimatedRowHeight={24} version={v} renderRow={row} scrollToIndex={at} />
</col>
```

With anything between the page and the list, such as a section with padding, let that give up room too, with `shrink minH={0}`:

```tsx
<col h="full">
  <text>Title</text>
  <col shrink minH={0} pad={12}>
    <virtualList key="rows" count={n} estimatedRowHeight={24} version={v} renderRow={row} scrollToIndex={at} />
  </col>
  <text>Footer</text>
</col>
```

A `virtualList` with `scrollY={false}` scrolls with the page, under whatever is above it, and still draws only what's near.

With a `rowKey`, a list holds still the first row in view as others come and go above it, even at the top of the page. Give the first
row the same key always for what's new there to be seen.

A list draws its rows again when its `version` changes. Without one, that's whenever anything the page reads does, such as each
letter typed. With one, a row that reads something `version` leaves out goes on showing what it did.

## Limits

A page may newly draw 4,000 things in a frame, each 200 bytes of text counting as one more. Long lists need `virtualList`, which
draws only what's in view. Code that runs longer than 50 ms at a time, or 200 ms between two frames, is stopped until the
plugin's files change.

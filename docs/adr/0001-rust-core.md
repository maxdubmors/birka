---
status: accepted
---

# Ядро и CLI на Rust с вкомпилированной SQLite

Ядро и CLI birka пишем на Rust. В пользу Rust два аргумента: эталонная C SQLite, вкомпилированная в бинарь (`rusqlite[bundled]`), и единственный зрелый путь встроить ядро in-process в будущие нативные приложения: в Swift через `uniffi`, в GTK под Linux как обычный crate (`gtk4-rs`). Go по критериям почти равноценен, но из Swift он доступен только через ручной C ABI, а его SQLite-драйверы либо заново реализуют файловые блокировки (pure-Go), либо лишают Go простой кросс-сборки (cgo). Подробности в [исследовании](https://github.com/maxdubmors/birka/issues/5) и [решении](https://github.com/maxdubmors/birka/issues/8).

## Considered Options

- **Go** уступил по взвешенной оценке (42 против 47). Его главное преимущество, кросс-сборка с одной машины, нам почти не нужно: проект открытый и лежит на GitHub, так что релизы собираются на нативных раннерах.
- **Системная libsqlite3 вместо `bundled`** отклонена. На 2026-11-22 WAL-reset bug, который портит БД, когда несколько процессов одновременно пишут и делают checkpoint (исправлен в 3.51.3), не закрыт в системной SQLite macOS 26, Ubuntu 24.04 и 26.04, Debian 12 и 13, Fedora 44, RHEL 9 и 10. Номер версии при старте ничего не доказывает: бэкпорты его не меняют, а Apple собирает SQLite из снимков trunk. beads тоже всегда поставлял свою SQLite.
- **Zig, Swift на сервере, TypeScript/Bun** отклонены: Zig ещё в версиях 0.x, Swift-сервер слабо поддерживает Linux-статику, у Bun бинарь 89 МБ.

## Consequences

- Поддерживаем только macOS и Linux, Windows не поддерживаем. POSIX-допущения в коде разрешены.
- Стек: `clap`, `rusqlite[bundled]`, `serde_json`, `axum` + `rust-embed` для web UI. Релизы собирает `dist` на нативных раннерах macOS и Linux.
- Строгие линты с первого коммита в `[workspace.lints]`: `clippy::pedantic` = deny; из `restriction` `unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `dbg_macro`, `print_stdout` (вне CLI-слоя); `unsafe_code = "forbid"` везде, кроме crate с FFI-биндингами. В CI: `cargo clippy --all-targets -- -D warnings` и `cargo fmt --check`. Код пишут агенты, человек отвечает за архитектуру и логику, а линты заменяют построчное ревью.
- Версия SQLite обновляется вместе с релизами birka, а не с ОС.
- Стор открывает только ядро. Тогда системная SQLite, которую нативное приложение получит по зависимостям, не тронет файл birka, и проблема двух копий SQLite в одном процессе не возникнет.

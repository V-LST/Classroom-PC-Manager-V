# Classroom PC manager

Открытое приложение для управления компьютерами учебного класса на **Windows и Ubuntu**, написанное на Rust с интерфейсом egui. Интерфейс — **русский и английский**.

Две программы:
- **Учитель** — список компьютеров, просмотр экранов и управление, чат, отправка файлов и учебные задания.
- **Ученик** — программа на учебном ПК и её системная часть.

Внутренние имена `vimora-*`, пути настроек и идентификаторы установки сохранены для совместимости с прежними версиями. Это не отдельные продукты.

## Возможности

- Миниатюры экранов и полноразмерный просмотр с управлением.
- Чат с выделением текста и копированием сообщений, передача файлов.
- Команды блокировки, показ экрана учителя, вопросы и тесты.
- Разделение компьютеров по комнатам, ограничения сайтов и приложений.
- Постоянная защита с локальным паролем/PIN и проверкой в системной части.
- Проверка подписанных обновлений.

Применяйте управление только на принадлежащих вам или разрешённых для администрирования компьютерах. Возможности зависят от ОС и прав доступа. Производительность удалённого экрана зависит от компьютеров и сети.

## Сборка

### Windows

Нужны Rust (MSVC), Visual Studio C++ Build Tools и NSIS. Обычный `build.bat` может предложить установку недостающих инструментов. Для сборки без автоматической установки:

```powershell
.\installer\windows\build.ps1 -NoInstallTools -TargetDir target\local-build
```

Результат: `dist/Classroom-PC-manager-<version>-windows-x64-setup.exe` и `dist/SHA256SUMS`. Эта команда **не устанавливает** программу и **не публикует** её. Локальная Windows-сборка без этапа подписи не является готовым подписанным обновлением.

### Ubuntu

```bash
./build.sh linux
# ./build.sh all — также Windows, с необходимыми инструментами кросс-компиляции
```

Скрипт может устанавливать недостающие инструменты. Linux-пакеты предназначены для Ubuntu 22.04+. Публикуемые обновления требуют подписи: см. [подготовку публикации](docs/GITHUB.md). Не создавайте новый ключ взамен ключа, которому уже доверяют установленные программы.

### Разработка

```bash
cargo run -p vimora-teacher
cargo run -p vimora-student -- --server 127.0.0.1:47801
cargo fmt --all --check
cargo clippy --workspace -- -D warnings
cargo test --workspace
```

Запускайте системные и блокирующие функции только на выделенном тестовом ПК/ВМ. Демо учителя (`VIMORA_DEMO=6`) не обнаруживает реальные ПК и не заменяет проверку удалённого управления.

## Установка и работа

Установщик Windows предлагает роль учителя или ученика. Установку роли ученика, системные задачи и реестр проверяйте на разрешённом тестовом ПК, не на рабочей машине разработчика.

На ПК учителя после установки доступно действие Проводника **«Отправить ученикам»**; в Windows 11 — через «Показать дополнительные параметры». Программа предлагает выбрать получателей; файл не отправляется всем автоматически.

В чате можно выделить текст мышью и нажать **Ctrl+C**, либо открыть контекстное меню сообщения и выбрать **«Копировать сообщение»**.

## Где взять логи

| Компонент Windows | Основной файл |
|---|---|
| Учитель | `%APPDATA%\vimora\teacher.log` |
| Пользовательская часть ученика | `%APPDATA%\vimora\agent.log` |
| Системная часть ученика | `%ProgramData%\Vimora\service.log` |
| Окна ученика | `%APPDATA%\vimora\chat.log`, `overlay.log`, `popup.log` и другие журналы по роли |

У учителя: **Настройки → О программе → Открыть папку логов**. При ошибке собирайте журнал вместе с архивами, а не всю папку настроек. В ней могут находиться секретные ключи.

Подробно: [диагностика](docs/DIAGNOSTICS.md), [подготовка GitHub](docs/GITHUB.md), [правила участия](CONTRIBUTING.md), [безопасность](SECURITY.md).

## Структура

```text
apps/vimora-teacher   программа учителя
apps/vimora-student   программа ученика и её системная часть
crates/vimora-core    протокол, сеть, захват, ввод, диагностика
crates/vimora-ui      компоненты интерфейса и переводы
crates/vimora-update  проверка и установка подписанных обновлений
installer/           упаковка Windows и Ubuntu
branding/            исходники оформления и инструменты генерации
assets/brand/        необходимые сборке ресурсы оформления
```

## Статус и ограничения

- Поведение постоянной блокировки после настоящего Restart Windows требует проверки на обновлённом установленном ученическом ПК; успешные unit-тесты не подтверждают весь путь запуска.
- Устранены отдельные ошибки соединения и задержки перерисовки; конкретные значения FPS/задержки на реальной паре ПК здесь не гарантируются.
- Журналирование best-effort: выключение питания, авария ОС, принудительное завершение или отказ диска могут не оставить последнюю запись.
- CI проверяет исходники; workflow подготовки сборок не публикует релиз. Перед первой публикацией необходимо устранить блокеры из [чек-листа GitHub](docs/GITHUB.md).

## Лицензирование и происхождение

Проект основан на Vimora. Существующие метаданные Cargo указывают **MIT**; авторство исходников и лицензии сторонних ресурсов должны сохраняться. В текущем дереве отсутствует корневой файл `LICENSE`: перед публичной загрузкой восстановите его из достоверного исходного проекта. Эта страница не заменяет текст лицензии и не назначает нового правообладателя.

Иконки Lucide используют ISC; шрифты и другие ресурсы сохраняют собственные лицензии. Проверьте комплект уведомлений для всех включённых ресурсов перед распространением.

---

## English

**Classroom PC manager** is a Rust/egui classroom management application for Windows and Ubuntu. It consists of two programs: **Teacher** and **Student**. The UI supports Russian and English; internal `vimora-*` identifiers remain unchanged for compatibility.

Build Windows using `installer/windows/build.ps1 -NoInstallTools`; build Ubuntu packages using `./build.sh linux`. Run `cargo fmt --all --check`, `cargo clippy --workspace -- -D warnings`, and `cargo test --workspace` before contributing. Build scripts may install missing tools unless explicitly disabled.

Chat messages support mouse text selection, Ctrl+C and a **Copy message** context action. Logs are stored next to user settings, with the Student system log under `%ProgramData%\Vimora`. Read the [diagnostics guide](docs/DIAGNOSTICS.md) before sharing any logs: do not share settings, pairing files, passwords or private keys.

Use only on computers you are authorized to manage. Real Windows restart behavior and end-to-end streaming performance still require dedicated-machine validation. Source preparation is not release publication. The missing original MIT license file and other [publication prerequisites](docs/GITHUB.md) must be resolved before uploading or distributing the project.

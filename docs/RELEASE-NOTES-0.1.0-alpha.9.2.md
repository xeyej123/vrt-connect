# VRT Connect Linux Edition 0.1.0-alpha.9.2

Первый публичный выпуск Linux Edition после независимого аудита порта.
Тег: `v0.1.0-alpha.9.2-linux`. Даты: 2026-12-14. Архитектура: x86_64.

Это предварительная версия. Она не заменяет Windows-релизы: существующие
Windows-сборки и теги не изменялись.

## Новые возможности

- **Linux TUN через systemd.** Непривилегированный клиент отправляет профиль и
  правила split tunneling службе `vrt-tunnel.service` по Unix-сокету
  `0660 root:vrtvpn`. Служба работает только с `CAP_NET_ADMIN`, создаёт
  отдельную таблицу nftables, policy routing, перенаправление DNS и
  восстанавливает сеть после сбоя клиента, ядра или службы.
- **Родной Linux-интерфейс.** На экране Split: `A` — установленные приложения,
  `F` — файлы, `I` — ручной путь, `P` — процессы. Windows-пути, `.exe`,
  настройки трея и Windows-only подсказки в Linux-режиме не показываются.
- **Каталог приложений.** Читаются desktop-записи APT/XDG, экспорты Flatpak и
  каталог Snap. Резолвятся symlink, `/usr/bin/env`, простые `exec`-обёртки,
  Flatpak `command=` и Snap `meta/snap.yaml` с `$SNAP`. Для Flatpak
  используется sandbox-путь `/app/...`, для Snap —
  `/snap/<name>/current/...`; компилятор заменяет ревизию на `[0-9]+`, поэтому
  обновление Snap не ломает правило.
- **Честная обработка неоднозначных запускаторов.** Обёртки вокруг общего
  интерпретатора (`python3`, `java -jar`, `sh -c`), command substitution и
  приложения с общим sandbox-путём не превращаются в широкое правило. Строка
  показывает «Запустите → P» или «Неоднозначный путь»; пользователь выбирает
  реальный процесс.
- **Флаги стран.** На Linux и других POSIX-терминалах поддержка Sixel
  проверяется запросами DA1 и `CSI 16 t`; при поддержке рисуется растровое
  изображение, иначе остаётся ISO-код. `VRT_SIXEL=0/1` отключает или
  принудительно включает проверку.
- **`vrt doctor`** проверяет версию, glibc, дистрибутив, systemd, службу,
  группу `vrtvpn`, сокет, TUN, nftables, оба ядра, DNS, IPv4/IPv6, маршруты,
  process discovery и backend split tunneling. `--json` не содержит секретов;
  при FAIL код возврата ненулевой.
- **Пакеты:** DEB, RPM, Arch, AppImage, portable-архив с клиентом и обоими
  ядрами, отдельный бинарник. `SHA256SUMS` приложен к релизу.

## Split tunneling

Три действия: `DIRECT` (вне VPN), `TUNNEL` (через профиль) и `BLOCK`
(отклонить). В режиме exclude несовпавший трафик идёт через VPN, в include —
напрямую.

Путь правила — абсолютный путь POSIX, чувствительный к регистру. VRT
канонизирует symlink, снимает маркер ` (deleted)` и сворачивает ревизию Snap.
Правило применяется к пути, который ядро сообщает в `/proc/<pid>/exe`, а не к
тексту desktop-записи.

Проверено на реальных сокетах:

- sing-box mixed inbound, TCP и UDP: правило TUNNEL попало в SOCKS-прокси и
  UDP-relay, BLOCK отклонён, несовпавший процесс пошёл напрямую;
- `scripts/linux/test-split.sh` — DIRECT/TUNNEL/BLOCK, include default, IPv6,
  два экземпляра и перезапуск (private network namespace); два разных JRE
  проверены на VM в Phase 2/3, в этом аудите Java пропущен — на хосте один JRE;
- каталог на живой системе: Firefox Snap, Sober Flatpak, APT-приложение;
- cgroup-идентификация: `app-flatpak-org.vinegarhq.Sober-*.scope` и
  `snap.firefox.firefox-*.scope`; у Sober реальный процесс — `/app/bin/sober`,
  у Firefox — `/snap/firefox/9036/usr/lib/firefox/firefox`.

`include_children` не реализован: sing-box не предоставляет ancestry-predicate.
Правило с этим флагом отклоняется, а не матчится шире, чем ожидает
пользователь.

## APT, Flatpak и Snap

| Источник | Как определяется | Что показывает VRT |
| --- | --- | --- |
| APT/XDG | desktop-запись, `Exec=`/`TryExec=` | канонизированный ELF или один `exec`-target |
| Flatpak | `X-Flatpak`, `metadata` (`command=`), cgroup при запуске | `/app/bin/<command>`; файл из deployment-каталога тоже маппится в `/app/...` |
| Snap | `X-SnapInstanceName`, `meta/snap.yaml`, `$SNAP`, cgroup | `/snap/<name>/current/...`; `/snap/bin/<app>` и symlink на него не ведут к snapd |

Запущенный процесс используется как доказательство только при точном
совпадении с объявленной командой или если запускатор непрозрачен. Помощники
(`bwrap`, `xdg-dbus-proxy`) не подменяют приложение.

## Исправления аудита

- Ручной ввод и symlink на `/snap/bin/<app>` резолвились в
  `/usr/lib/snapd/snapd`; теперь — в приложение Snap.
- `/snap/bin/<snap>.<app>` больше не откатывается молча к приложению по
  умолчанию; неизвестное имя отклоняется.
- Файл, выбранный внутри Flatpak deployment, сохранялся с хешем развёртывания
  и никогда не совпадал с `/proc/<pid>/exe`; теперь сохраняется `/app/...`.
- Запущенный helper больше не может заменить объявленный бинарник приложения.
- На Linux скрыта настройка Windows **Bypass Local Network** и убрано ложное
  «Не удалось прочитать сетевые интерфейсы». Частные/LAN-диапазоны в Linux
  всегда идут напрямую.
- Включение Bypass Local Network в Linux local-proxy больше не приводит к
  ошибке неподдерживаемого обнаружения сетей.
- При выключенном IPv6 больше не устанавливаются IPv6-маршруты и не
  требуется IPv6-проверка; IPv4-only хост подключается, а немаркированный
  IPv6 отбрасывается защитой.
- Демон находит высшую установленную версию sing-box, если путь по умолчанию
  в unit устарел.
- Linux-подсказки Split больше не содержат Windows-формулировку `EXE`.
- Добавлены тесты на escape regex, имена Snap-приложений, Flatpak host-path и
  helper-процессы.

## Поддерживаемые системы

| Система | Статус |
| --- | --- |
| Ubuntu 26.10 (glibc 2.44, systemd 261, nftables 1.1.6) | Основная цель; установка и запуск проверены |
| Ubuntu 24.04 LTS (glibc 2.39) | Поддерживается, регрессионно проверена |
| Debian 13 (glibc 2.39) | Ожидается; отдельно не проверялась |
| Fedora / RHEL / openSUSE | RPM собран и проверен по содержимому; установка на этих системах в этом аудите не выполнялась |
| Arch Linux | Пакет `.pkg.tar.zst` собран и проверен по содержимому; установка не выполнялась |
| Ubuntu 22.04 (glibc 2.35) | Не поддерживается |

Минимум — glibc 2.39. Пакеты Flatpak и Snap не выпускаются: привилегированную
службу и `/dev/net/tun` нельзя предоставить из этих песочниц.

## Установка

```sh
sudo apt install ./vrt-connect_0.1.0.alpha.9.2_amd64.deb
vrt doctor
vrt
```

Пакет создаёт группу `vrtvpn`, добавляет установившего пользователя, включает и
запускает `vrt-tunnel.service`, ставит оба ядра и ярлык. После первой установки
нужно выйти и войти снова, чтобы применилось членство в группе. Служба сама не
подключает VPN.

Обновление с alpha.9.1 сохраняет `config.json`, профили, подписки и состояние
службы. Удаление пакета не удаляет пользовательские данные.

## Проверка перед публикацией

- `cargo fmt`, `cargo clippy -- -D warnings`, `cargo test --workspace`:
  252 passed, 0 failed, 1 ignored.
- `test-tun.sh` в приватном netns: MTU 1420, IPv4/IPv6 TCP/UDP, LAN direct,
  DNS hijack, domain split, отказ при чужом TUN, откат после сбоя ядра,
  клиента и демона, чужая nftables-таблица сохранена — PASS.
- `test-split.sh` в приватном netns: TUNNEL/DIRECT/BLOCK, include default,
  IPv6, несколько экземпляров, перезапуск — PASS. Java-подтест пропущен: на
  хосте только один JRE (проверен ранее на VM).
- Установка `0.1.0~alpha.9.1` → `0.1.0~alpha.9.2`: PASS. `config.json` и оба
  файла подписок побайтно не изменились; служба перезапущена с новым
  бинарником; `vrt doctor` — 20 проверок, 0 проблем (только WARN IPv6).
- В установленной TUI на GNOME/Wayland каталог `A` показывает Firefox Snap и
  Sober Flatpak; правила сохраняются после перезапуска. ISO-fallback проверен
  в kitty; Sixel-растры проверены в PTY с эмуляцией DA1/CSI 16t (8 флагов
  декодированы и просмотрены), физического Sixel-дисплея в аудите не было.
- TCP и UDP process matching проверены rootless-тестом sing-box mixed inbound.
- Ядра сверены с официальными архивами; все пакеты используют один и тот же
  бинарник `vrt` и одинаковые версии ядер.

## Известные ограничения

- Нет kill switch. Во время сеанса немаркированный трафик отбрасывается
  (fail-closed), после сбоя сеть восстанавливается (fail-open). Это не
  заявляется как kill switch.
- Xray TUN и scoped-маршруты не реализованы и отклоняются явно. Xray доступен
  только в режиме локального прокси.
- Linux TUN маршрутизирует всю систему и отказывается стартовать при другом
  активном TUN/WireGuard/XFRM/VTI.
- Нет сопоставления по родительскому процессу.
- Подключение к реальному VPN-провайдеру в этом аудите не выполнялось: нет
  подписки/учётных данных. TUN, DNS и split проверены с локальными фикстурами;
  это не заменяет проверку на живом провайдере.
- Независимый аудит безопасности не проводился.
- Windows-сборки не менялись и не перевыпускались.

## Целостность

- `SHA256SUMS` приложен к релизу и покрывает все артефакты.
- Ядра: sing-box 1.14.6 и Xray 26.11.9. Архивы сверены с SHA-256 публикаций
  SagerNet и XTLS; извлечённые файлы побайтно совпадают с упакованными.
- Версия `0.1.0-alpha.9.2` согласована в `Cargo.toml`, `Cargo.lock`, пакетах,
  TUI и `vrt --version`. Форматы записи эквивалентны: DEB и RPM используют
  `0.1.0~alpha.9.2` (tilde задаёт порядок предварительной версии), Arch —
  `0.1.0alpha.9.2` (Arch не допускает `-` в `pkgver`), AppImage и portable —
  `0.1.0-alpha.9.2`. GitHub заменяет `~` в именах приложенных файлов на `.`:
  опубликованные DEB/RPM называются `vrt-connect_0.1.0.alpha.9.2_amd64.deb` и
  `vrt-connect-linux-0.1.0.alpha.9.2-1.x86_64.rpm`; внутри пакета версия
  остаётся `0.1.0~alpha.9.2`.

## Ссылки

- [Установка](https://github.com/xeyej123/vrt-connect/blob/linux/ubuntu/docs/LINUX_INSTALLATION.md)
- [Архитектура](https://github.com/xeyej123/vrt-connect/blob/linux/ubuntu/docs/LINUX_ARCHITECTURE.md)
- [Split tunneling](https://github.com/xeyej123/vrt-connect/blob/linux/ubuntu/docs/LINUX_SPLIT_TUNNELING.md)
- [Диагностика](https://github.com/xeyej123/vrt-connect/blob/linux/ubuntu/docs/LINUX_TROUBLESHOOTING.md)
- [Отчёт о тестах](https://github.com/xeyej123/vrt-connect/blob/linux/ubuntu/docs/LINUX_TEST_REPORT.md)
- [Changelog](https://github.com/xeyej123/vrt-connect/blob/linux/ubuntu/CHANGELOG.md)

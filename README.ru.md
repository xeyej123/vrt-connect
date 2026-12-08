# VRT Connect

![VRT Connect — BEYOND THE INTERFACE](assets/banner.svg)

[English](README.md) | **Русский**

[![Релиз](assets/badges/release.svg?v=3)](https://github.com/xeyej123/vrt-connect/releases/tag/v0.1.0-alpha.8)
[![Платформа](assets/badges/platform.svg?v=3)](#требования)
[![Лицензия](assets/badges/license.svg?v=3)](LICENSE)
[![Donate · RUB](assets/badges/donate.svg?v=3)](https://yoomoney.ru/quickpay/fundraise/widget?billNumber=1M1G8OHT44A.261208)

> Нативный VPN- и прокси-клиент для Windows 11 и Linux на Rust с терминальным интерфейсом и CLI.

**[Возможности](#возможности-alpha8)** · **[Скачать](#скачать)** · **[Первый запуск](#первый-запуск)** · **[Раздельное туннелирование](#раздельное-туннелирование)** · **[Требования](#требования)** · **[Ограничения](#известные-ограничения)** · **[В разработке](#в-разработке)** · **[Сборка](#сборка-из-исходников)** · **[Поддержка](#поддержать-разработку)**

## Скачать

Это предварительные версии: Windows `v0.1.0-alpha.8`, Linux Edition `v0.1.0-alpha.7-linux.4`. Перед запуском проверяйте контрольные суммы.

### Windows 11 x64

[Установщик](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/VRT-Connect-Setup-x64.exe) · [Portable ZIP](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/vrt-0.1.0-alpha.8-windows-x64.zip) · [SHA256SUMS.txt](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/SHA256SUMS.txt) · [Страница релиза](https://github.com/xeyej123/vrt-connect/releases/tag/v0.1.0-alpha.8)

### Linux Edition x86_64

[DEB](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/vrt-connect-linux_0.1.0-alpha.7-4_amd64.deb) · [RPM](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/vrt-connect-linux-0.1.0-alpha.7-4.x86_64.rpm) · [Arch](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/vrt-connect-linux-0.1.0alpha7-4-x86_64.pkg.tar.zst) · [Portable tar.xz](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/vrt-connect-linux-0.1.0alpha7-4-x86_64.tar.xz) · [Исходники](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/vrt-connect-linux-source.tar.gz) · [SHA256SUMS](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/SHA256SUMS)

Документы Linux Edition: [RELEASE-NOTES.md](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/RELEASE-NOTES.md) · [LINUX-TUN.md](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/LINUX-TUN.md) · [TEST-REPORT.md](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.7-linux.4/TEST-REPORT.md) · [Страница релиза](https://github.com/xeyej123/vrt-connect/releases/tag/v0.1.0-alpha.7-linux.4)

Linux Edition — сборка линейки alpha.7. Пакеты DEB, RPM и Arch при первой установке включают systemd-службу `vrt-tunnel.service`; она ждёт команды CONNECT и сама не подключает VPN. Доступ клиента к службе определяет группа `vrtvpn`. Поддержка Xray TUN и per-app-маршрутизации остаётся открытой задачей. Перед подключением прочитайте заметки к релизу.

## Возможности alpha.8

VRT Connect — приложение на Rust от Vector Runtime Technologies. Терминальный интерфейс Ratatui и CLI используют общий код профилей, подписок и управления ядрами. Сетевые ядра — внешние неизменённые исполняемые файлы sing-box и Xray-core.

- **Windows TUN:** sing-box через Wintun и минимальную службу `VRTConnectTunnel`. Изменения маршрутов и DNS журналируются для отката.
- **Локальный прокси:** SOCKS и HTTP слушают только loopback; для этого режима права администратора не нужны.
- **Split Tunneling:** правила `DIRECT`, `TUNNEL` и `BLOCK` для приложений по полному пути к исполняемому файлу; режимы include и exclude. Требуется sing-box TUN.
- **Bypass Russian Domains:** необязательная маршрутизация `ru`, `.рф`, `su`, категорий GeoIP/GeoSite и доменных суффиксов с действиями `DIRECT`, `TUNNEL` или `BLOCK`.
- **Bypass Local Network:** обнаружение физических интерфейсов Ethernet/Wi-Fi и подключённых подсетей IPv4/IPv6. При включённой опции эти подсети идут напрямую через соответствующий интерфейс; другие частные диапазоны остаются в VPN. При выключенной опции сохраняется прежнее поведение alpha.8 `ip_is_private → direct`.
- **Локальный DNS:** sing-box может отправлять запросы для `.local`, `.lan`, `home.arpa` на обнаруженный DNS-резолвер внутри локальной подсети. Динамические WFP-разрешения ограничены адресами обнаруженных резолверов, портом 53 и TCP/UDP.
- **TUI:** семь экранов, управление клавиатурой и мышью, английский и русский языки; семь встроенных тем, группы провайдеров, сортировка, поиск, флаги стран через Sixel с ISO-fallback.
- **CLI:** импорт и обновление подписок, список профилей, запуск профиля, проверка split-конфигурации и диагностика маршрутов/процессов. Вывод `--json` очищается от секретов.

### Протоколы и транспорты

Модель профилей поддерживает VLESS, VMess, Trojan, Shadowsocks, Hysteria2, TUIC, SOCKS5, HTTP и WireGuard. Безопасность и транспорты включают TLS, REALITY, TCP, UDP-протоколы, WebSocket, gRPC, XHTTP, HTTPUpgrade и QUIC — в зависимости от поддержки выбранного ядра.

| Ядро | Использование в alpha.8 |
| --- | --- |
| sing-box 1.14.5 | TUN, split tunneling и поддерживаемые протоколы профилей |
| Xray-core 26.11.9 | VLESS, VMess, Trojan, Shadowsocks, SOCKS5 и HTTP в режиме локального прокси; режима Windows TUN в VRT нет |

Поддержка зависит от ядра и параметров конкретного профиля. Перед использованием проверьте конфигурацию провайдера.

### Форматы подписок

VRT импортирует поддерживаемые URI-ссылки, списки URI, стандартные и URL-safe Base64-списки, Xray JSON, sing-box JSON и Clash/Mihomo YAML. YAML-импорт обрабатывает записи прокси; alpha.8 **не сохраняет** `proxy-groups` и их автоматические селекторы. Поддерживаются заголовки с информацией об использовании подписки. Содержимое подписки считается недоверенным вводом: оно разбирается как данные и не выполняется.

## Первый запуск

1. Скачайте [установщик Windows](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/VRT-Connect-Setup-x64.exe) или [portable ZIP](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/vrt-0.1.0-alpha.8-windows-x64.zip) и проверьте файл по [`SHA256SUMS.txt`](https://github.com/xeyej123/vrt-connect/releases/download/v0.1.0-alpha.8/SHA256SUMS.txt) командой `Get-FileHash .\VRT-Connect-Setup-x64.exe -Algorithm SHA256` (или укажите имя ZIP). Сравните результат с соответствующей суммой до запуска. Файлы не подписаны Authenticode; Windows может показать предупреждение SmartScreen.
2. Запустите `vrt.exe`. В TUI откройте **Subscriptions**, нажмите `A` и добавьте HTTPS-подписку, затем выберите узел в **Profiles**.
3. В Windows TUI по умолчанию использует TUN. Нажмите `C` для подключения и `D` для отключения. Клавиша `M` переключает режим локального прокси. TUN требует установленной службы VRT и подтверждения прав администратора по запросу Windows.
4. В режиме локального прокси настройте приложение на `127.0.0.1:2080` (SOCKS) или `127.0.0.1:2081` (HTTP). VRT автоматически не меняет системные настройки прокси Windows.

Установщик обновляет существующую Windows-установку. Portable ZIP содержит те же клиент и сетевые ядра. Пользовательские данные хранятся в `%LOCALAPPDATA%\VRT\VRTConnect\data` и сохраняются при обновлении. Для Linux установите пакет Edition для вашего дистрибутива и следуйте `RELEASE-NOTES.md` и `LINUX-TUN.md` из того же релиза.

## Раздельное туннелирование

Правила приложений проверяются по порядку и сопоставляются с полным путём к исполняемому файлу, которому принадлежит соединение:

- `DIRECT` отправляет совпавший трафик вне VPN.
- `TUNNEL` отправляет его через выбранный профиль VPN.
- `BLOCK` блокирует его.

В режиме **exclude** трафик без совпавшего правила идёт через VPN. В режиме **include** — напрямую. Для правил нужны sing-box TUN и полный путь `.exe` с буквой диска. Сопоставление по родительскому процессу не реализовано; правила с дочерними процессами отклоняются.

Пресет российских доменов и правила локальной сети независимы. Явные правила приложений и доменов имеют приоритет над исключениями локальной сети. Подробнее: [Split Domains](docs/SPLIT-DOMAINS.md) и [Bypass Local Network](docs/LOCAL-NETWORK-BYPASS.md).

## Требования

- Windows 11 x64 (22H2 или новее).
- Официальные ядра из релизного архива: sing-box 1.14.5 и Xray 26.11.9.
- Для TUN требуются служба VRT для Windows и подписанный драйвер Wintun. Режим локального прокси не требует повышения прав.
- Отдельное издание для Linux (линейка alpha.7, x86_64) публикуется в [релизах](https://github.com/xeyej123/vrt-connect/releases) в форматах DEB, RPM, Arch и portable-архив; для TUN в нём используется systemd-служба `vrt-tunnel.service`. Его ограничения описаны в заметках к релизу.

## Известные ограничения

- Это предварительная альфа, а не стабильная версия. Форматы профилей, настройки и CLI могут измениться.
- Живая проверка WFP в изолированной Windows VM ещё не выполнена. Unit/config-тесты и пользовательские проверки не заменяют лабораторный тест.
- Совместимость mDNS и SSDP с реальными устройствами проверена не полностью. На обнаружение влияют выбор интерфейса и multicast-маршрутизация Windows.
- При изменении обнаруженной локальной подсети или резолвера TUN-сессия завершается. Переподключитесь, чтобы применить новую сеть; автоматического переподключения нет.
- Прямой DNS разрешён только к обнаруженным локальным резолверам. Остальные DNS-запросы вне TUN блокируются защитой VRT; сторонняя WFP-политика также может блокировать запрос.
- Маршрутизация DNS локальных суффиксов реализована в sing-box. В режиме локального прокси Xray не перехватывает DNS так же, как TUN.
- Не реализованы правила `include_children`, общий kill switch и автоматическая настройка системного прокси Windows.
- Метрики зависят от выбранного ядра; недоступные значения отображаются как `N/A`.
- Alpha.8 предназначена только для Windows. Независимый аудит безопасности не проводился.

## В разработке

**Auto Server Select** разрабатывается отдельно и **не входит в alpha.8**. Прототип распознаёт явно названные узлы-селекторы («Авто», «Auto», «Самый быстрый»), измеряет TCP-время соединения с кандидатами из той же подписки и может ограничивать список страной из имени селектора. Исходный узел остаётся запасным вариантом, если кандидаты не отвечают. `proxy-groups` Clash/Mihomo в alpha.8 не импортируются. Функция пока не является выпущенной или поддерживаемой возможностью alpha.8.

## Сборка из исходников

Требуются Windows 11 x64, Rust 1.85+ с MSVC toolchain, Visual Studio Build Tools 2022 и Windows 11 SDK.

```powershell
git clone https://github.com/xeyej123/vrt-connect.git
cd vrt-connect
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release
```

Подробности сборки и тестирования — в [AGENTS.md](AGENTS.md). Ядра следует брать из официальных проектов [sing-box](https://github.com/SagerNet/sing-box/releases) и [Xray-core](https://github.com/XTLS/Xray-core) и проверять по опубликованным хешам. Оформление репозитория обновляется командой `python scripts/Generate-RepoArt.py`.

## Поддержать разработку

VRT Connect остаётся бесплатным приложением с открытым исходным кодом. Все текущие и будущие функции доступны каждому без оплаты.

Добровольные пожертвования в рублях через [ЮMoney](https://yoomoney.ru/quickpay/fundraise/widget?billNumber=1M1G8OHT44A.261208) помогают оплачивать инструменты разработки, тестирование и дальнейшее развитие VRT Connect. Поддержка полностью добровольна и не открывает и не меняет ничего в приложении.

[Пожертвовать · RUB](https://yoomoney.ru/quickpay/fundraise/widget?billNumber=1M1G8OHT44A.261208)

## Информация о проекте

- [История изменений](CHANGELOG.md)
- [Политика безопасности](SECURITY.md)
- [Сторонние компоненты и лицензии](THIRD-PARTY-NOTICES.md)
- [Дорожная карта](docs/ROADMAP.md)
- [Сообщить о проблеме](https://github.com/xeyej123/vrt-connect/issues)

VRT Connect распространяется по лицензии [GPL-3.0-or-later](LICENSE). Проект независим и не связан с sing-box, Xray-core или Wintun.

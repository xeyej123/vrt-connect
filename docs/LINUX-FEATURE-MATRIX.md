# Матрица функций Linux Edition до интеграции

Статусы отражают воспроизведённые результаты или отсутствие подтверждения.

| Функция Windows | Linux `b0a5fdc` | Основание |
| --- | --- | --- |
| Импорт URI, Base64, Clash, Xray и sing-box JSON, дедупликация, настройки, HWID, темы и RU/EN | IMPLEMENTED | Rust-тесты и пробный запуск из пакета |
| Dashboard, профили, подписки, настройки, поиск, диалоги, клавиатура и мышь | PARTIAL | Общий интерфейс и клавиатурный сценарий в PTY; полная матрица ввода не проверялась |
| Внешний IP, статистика, скорость, графики, состояние ядра | PARTIAL | Реальные метрики и отдельная CLI-проверка IP; нет полного стенда |
| Профили, группы провайдеров, HALF/Sixel и ISO флаги | NOT IMPLEMENTED | Актуальные группы и флаги находятся в Windows-снимке |
| Proxy Mode sing-box и Xray | IMPLEMENTED | Реальные процессы и SOCKS-тесты обоих ядер |
| TUN sing-box, IPv4/IPv6, TCP/UDP, MTU и обход ядра | PARTIAL | Сетевой обмен в namespace; реальный uplink и вариации MTU не проверены |
| Xray TUN | NOT IMPLEMENTED | Для Linux TUN используется sing-box |
| DNS/DoH и совместимость с системным резолвером | PARTIAL | Проверен путь запроса через прокси; нет полного DNS-ответа и очистки прежних conntrack-потоков |
| Per-App DIRECT/TUNNEL/BLOCK | NOT IMPLEMENTED | Linux-сервис отклоняет прикладные правила |
| Per-Domain, приоритеты, B/G/O и GeoIP/GeoSite RU | NOT IMPLEMENTED | Политика найдена в Windows-снимке |
| systemd, Unix IPC и автоматический rollback | PARTIAL | Namespace и имитация остановки cgroup; требуется загруженная VM |
| Wintun, WFP, Windows console/installer | PLATFORM SPECIFIC | Windows backend |
| Pacman, portable, XDG | IMPLEMENTED | Выделенный тестовый корень и portable smoke |
| DEB/RPM и Windows-сборка | BLOCKED | Нет воспроизведённой проверки в соответствующих средах |

## После интеграции Windows alpha.7

| Функция | Состояние | Проверка или ограничение |
| --- | --- | --- |
| VLESS, VMess, Trojan, Shadowsocks, Hysteria2, TUIC, SOCKS, HTTP, WireGuard | PARTIAL | Прежние модели, импорт и ограничения ядер сохранены; полная матрица реальных серверов открыта |
| Подписки, профили, настройки, схема и сохранение темы | IMPLEMENTED | Тесты общего workspace |
| Группы провайдеров, поиск, диалоги, семь тем, RU/EN | IMPLEMENTED | Общий Ratatui-код и тесты представления; системное мышиное управление отдельно не проверялось |
| Флаги HALF/Sixel и ISO fallback | PARTIAL | Общий растровый рендерер и выбор Linux-терминала; матрица реальных эмуляторов открыта |
| sing-box / Xray Proxy Mode | IMPLEMENTED | Реальные SOCKS lifecycle и доменные тесты |
| Подключение sing-box TUN, TCP/UDP IPv4/IPv6 | PARTIAL | Namespace с отдельным uplink; VM и реальные серверы не проверены |
| Xray TUN | NOT IMPLEMENTED | Xray поддерживается в Proxy Mode |
| MTU и обход ядра | PARTIAL | Настраиваемый MTU и проверка маршрута с меткой; матрица MTU не выполнялась |
| Domain DIRECT/TUNNEL/BLOCK, `.ru`, `.рф`, `.su` и приоритет исключений | IMPLEMENTED | Реальный Linux TUN с veth, HTTP peer и отдельным SOCKS upstream |
| B/G/O, GeoIP RU, GeoSite RU | PARTIAL | Сохранены управление и данные. Proxy Mode проверен с обоими ядрами. TUN загрузил оба rule set; отдельная проверка геосовпадений через TUN открыта |
| Точный домен отдельно от суффикса и импорт списков доменов | NOT IMPLEMENTED | Эталонный редактор использует суффиксы |
| Per-App DIRECT/TUNNEL/BLOCK, пути, процессы | NOT IMPLEMENTED | Правила Windows сохранены; Linux TUN отклоняет их |
| DNS и DoH | PARTIAL | Stub → туннель к адресу DoH; полноценный ответ DoH, отдельный DIRECT DNS и conntrack после отключения открыты |
| QUIC и испытания с реальными серверами | BLOCKED | Нужен изолированный VM-стенд с тестовыми профилями |
| Состояние, счётчики, графики, внешние адреса | PARTIAL | Общий TUI и реальные счётчики, CLI проверки адресов; поле внешнего IP в Dashboard открыто |
| Права доступа, Unix IPC, watchdog, восстановление | PARTIAL | Гибель ядра/клиента и имитация cgroup проверены. Боевой systemd и DNS rollback открыты |
| Windows WFP/Wintun, installer, launcher | PLATFORM SPECIFIC | Файлы Windows перенесены в снимок; MSVC-сборка BLOCKED |
| Arch-пакет, portable, XDG | IMPLEMENTED | makepkg, обновление alpha.1 → alpha.7 и удаление в тестовом корне; сохранение XDG и portable smoke |
| DEB Debian 13, RPM Fedora 43 | PARTIAL | Установка, переустановка, удаление и TUN в chroot/network namespace; отдельные загрузки в VM открыты |
| Ubuntu, Mint, RHEL, openSUSE | BLOCKED | Отдельных прогонов не было; общий ELF требует GLIBC_2.39 |

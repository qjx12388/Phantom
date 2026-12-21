# Phantom

[中文](#中文) · [English](#english) · [日本語](#日本語) · [Español](#español) · [العربية](#العربية)

---

## 中文

<table>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/desktop-workspace.png" alt="桌面分屏工作区与终端检查器 HUD" width="100%" />
      <br />
      <sub>桌面分屏工作区与终端检查器 HUD</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/command-palette-search.png" alt="命令面板与回滚正则搜索" width="100%" />
      <br />
      <sub>命令面板与回滚正则搜索</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/session-ssh-switcher.png" alt="E2EE 会话复用与 SSH 主机切换器" width="100%" />
      <br />
      <sub>E2EE 会话复用与 SSH 主机切换器</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/mobile-terminal.png" alt="移动端终端与触控快捷按键栏" width="160" />
      <br />
      <sub>移动端终端与触控快捷按键栏</sub>
    </td>
  </tr>
</table>

**Phantom（仓库 `ghostty-rust`）** 是一个使用纯 Rust（Edition 2024，v0.0.3，MIT / Apache-2.0 双许可）编写的超低资源占用、GPU 加速跨平台终端模拟器，内置持久化会话复用、原生 SSH/SFTP 与端到端加密（E2EE）实时同步。

- **核心架构（12-crate 工作区）**：
  - **VT 引擎（`phantom-vt`）**：带 SIMD ASCII 快路径的 VT500 状态机、紧凑 8 字节单元格、64 行分页回滚缓冲与 LZ4 冷页压缩、压缩历史增量/正则搜索、CJK/宽字符、超链接、语义提示区块及 Kitty 键盘/图形协议。
  - **GPU 渲染与界面（`phantom-gpu`、`phantom-ui`）**：基于 `wgpu` 31、WGSL 着色器与 `cosmic-text`/`swash` 实现按需扩展字形图集（512×512 至 2048×2048）；支持分屏布局、弹簧滚动动画、命令面板、搜索栏、会话切换器、检查器 HUD 与移动端快捷栏。
  - **配置与主题（`phantom-config`）**：兼容 Ghostty 1.4.0 的 211 项配置键及 TOML 格式，内置多套配色主题，支持文件热重载。
  - **本地 PTY 与 SSH/SFTP（`phantom-pty`、`phantom-ssh`）**：跨平台本地 PTY 与 Shell 集成；基于 `russh`/`russh-sftp` 的纯 Rust 异步 SSH2 客户端与 `known_hosts` 主机密钥校验。
  - **E2EE 同步与守护进程（`phantom-sync`、`phantom-mux`、`phantomd`）**：采用 Ed25519 + X25519 + HKDF-SHA256 + ChaCha20-Poly1305 加密，支持 QUIC（默认 `7420`）与 WebSocket（默认 `7421`）回退，提供基于 HLC 的 CRDT 状态同步与持久化会话复用。
- **支持平台与交付**：通过 CI 构建发布 macOS（arm64/x86_64 `.dmg`/`.tar.gz`）、Linux（x86_64/arm64 `.deb`/`.tar.gz`）、Windows（x86_64 `.zip`）、Android（通用 `.apk`）和 iOS（`XCFramework`、未签名 `.ipa` 及模拟器应用）。

---

## English

<table>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/desktop-workspace.png" alt="Desktop Split-Pane Workspace &amp; Inspector HUD" width="100%" />
      <br />
      <sub>Desktop Split-Pane Workspace &amp; Inspector HUD</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/command-palette-search.png" alt="Command Palette &amp; Scrollback Regex Search" width="100%" />
      <br />
      <sub>Command Palette &amp; Scrollback Regex Search</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/session-ssh-switcher.png" alt="E2EE Session Multiplexer &amp; SSH Host Switcher" width="100%" />
      <br />
      <sub>E2EE Session Multiplexer &amp; SSH Host Switcher</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/mobile-terminal.png" alt="Mobile Terminal &amp; Touch Accessory Keybar" width="160" />
      <br />
      <sub>Mobile Terminal &amp; Touch Accessory Keybar</sub>
    </td>
  </tr>
</table>

**Phantom** (repository `ghostty-rust`) is an ultra-low-resource, GPU-accelerated, cross-platform terminal emulator written in pure Rust (Edition 2024, v0.0.3, dual-licensed `MIT OR Apache-2.0`) featuring persistent session multiplexing, built-in SSH/SFTP, and real-time end-to-end encrypted (E2EE) sync.

- **Core Architecture (12-member Cargo workspace)**:
  - **VT Engine (`phantom-vt`)**: VT500 parser with a SIMD ASCII fast path, compact 8-byte cells, 64-row paged scrollback with LZ4 cold-page compression, incremental literal/regex search over compressed history, CJK/wide-character & grapheme support, hyperlinks, semantic prompt zones, and Kitty keyboard/graphics protocols.
  - **GPU Renderer & UI (`phantom-gpu`, `phantom-ui`)**: Built on `wgpu` 31, WGSL shaders, and `cosmic-text`/`swash` with a demand-paged glyph atlas (512×512 up to 2048×2048); provides split panes, spring-animated scrolling, command palette, search bar, session switcher, inspector HUD, and a mobile touch bar.
  - **Configuration (`phantom-config`)**: Supports Ghostty 1.4.0 parity (211 known keys) alongside TOML configs, built-in themes, and live hot-reload.
  - **Local PTY & SSH/SFTP (`phantom-pty`, `phantom-ssh`)**: Cross-platform local PTY spawning with shell integration, plus a pure-Rust async SSH2/SFTP client (`russh`, `russh-sftp`) with `known_hosts` verification.
  - **E2EE Sync & Multiplexer Daemon (`phantom-sync`, `phantom-mux`, `phantomd`)**: Uses Ed25519 identity, X25519 key exchange, HKDF-SHA256, and ChaCha20-Poly1305 over QUIC (default port `7420`) with WebSocket fallback (`7421`), combining an HLC-based CRDT state store with persistent local/SSH terminal session multiplexing.
- **Target Platforms & Releases**: CI packages macOS (`arm64`/`x86_64` `.dmg` & `.tar.gz`), Linux (`x86_64`/`arm64` `.deb` & `.tar.gz`), Windows (`x86_64` `.zip`), Android (universal `.apk`), and iOS (`XCFramework`, unsigned `.ipa`, and simulator `.app`).

---

## 日本語

<table>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/desktop-workspace.png" alt="デスクトップ画面分割ワークスペース＆インスペクタ HUD" width="100%" />
      <br />
      <sub>デスクトップ画面分割ワークスペース＆インスペクタ HUD</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/command-palette-search.png" alt="コマンドパレット＆スクロールバック正規表現検索" width="100%" />
      <br />
      <sub>コマンドパレット＆スクロールバック正規表現検索</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/session-ssh-switcher.png" alt="E2EE セッションマルチプレクサ＆SSH ホストスイッチャ" width="100%" />
      <br />
      <sub>E2EE セッションマルチプレクサ＆SSH ホストスイッチャ</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/mobile-terminal.png" alt="モバイル端末＆タッチ補助キーバー" width="160" />
      <br />
      <sub>モバイル端末＆タッチ補助キーバー</sub>
    </td>
  </tr>
</table>

**Phantom**（リポジトリ `ghostty-rust`）は、純粋な Rust（Edition 2024、v0.0.3、`MIT OR Apache-2.0` デュアルライセンス）で開発された、超低リソース・GPU アクセラレーション対応のクロスプラットフォーム端末エミュレータです。永続セッションのマルチプレクシング、内蔵 SSH/SFTP、リアルタイムのエンドツーエンド暗号化（E2EE）同期を備えています。

- **コアアーキテクチャ（12 クレートのワークスペース）**：
  - **VT エンジン（`phantom-vt`）**：SIMD ASCII 高速パスを備えた VT500 パーサ、コンパクトな 8 バイトセル、64 行ページングと LZ4 コールドページ圧縮によるスクロールバック、圧縮履歴のインクリメンタル／正規表現検索、CJK／全角文字・ハイパーリンク・セマンティックプロンプト領域・Kitty キーボード／グラフィックスプロトコルに対応。
  - **GPU レンダラと UI（`phantom-gpu`、`phantom-ui`）**：`wgpu` 31、WGSL シェーダ、`cosmic-text`/`swash` を用いたオンデマンド拡張グリフアトラス（512×512〜2048×2048）を実装。画面分割、スプリングアニメーション付きスクロール、コマンドパレット、検索バー、セッションスイッチャ、インスペクタ HUD、モバイル用タッチバーを提供。
  - **設定とテーマ（`phantom-config`）**：Ghostty 1.4.0 互換の 211 キーおよび TOML 設定、内蔵テーマ、ファイル監視によるホットリロードに対応。
  - **ローカル PTY・SSH/SFTP（`phantom-pty`、`phantom-ssh`）**：クロスプラットフォームのローカル PTY 起動とシェル統合、`russh`/`russh-sftp` による純 Rust 非同期 SSH2/SFTP クライアントおよび `known_hosts` 検証を内蔵。
  - **E2EE 同期とデーモン（`phantom-sync`、`phantom-mux`、`phantomd`）**：Ed25519、X25519、HKDF-SHA256、ChaCha20-Poly1305 で暗号化し、QUIC（既定ポート `7420`）と WebSocket フォールバック（`7421`）上で HLC ベースの CRDT 状態同期と永続セッション管理を実行。
- **対応プラットフォームと配布形式**：CI により macOS（arm64/x86_64 `.dmg`/`.tar.gz`）、Linux（x86_64/arm64 `.deb`/`.tar.gz`）、Windows（x86_64 `.zip`）、Android（ユニバーサル `.apk`）、iOS（`XCFramework`・未署名 `.ipa`・シミュレータ `.app`）をビルド・リリース。

---

## Español

<table>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/desktop-workspace.png" alt="Espacio de trabajo dividido y HUD Inspector" width="100%" />
      <br />
      <sub>Espacio de trabajo dividido y HUD Inspector</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/command-palette-search.png" alt="Paleta de comandos y búsqueda regex en historial" width="100%" />
      <br />
      <sub>Paleta de comandos y búsqueda regex en historial</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/session-ssh-switcher.png" alt="Multiplexor de sesiones E2EE y selector SSH" width="100%" />
      <br />
      <sub>Multiplexor de sesiones E2EE y selector SSH</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/mobile-terminal.png" alt="Terminal móvil y barra táctil de teclas" width="160" />
      <br />
      <sub>Terminal móvil y barra táctil de teclas</sub>
    </td>
  </tr>
</table>

**Phantom** (repositorio `ghostty-rust`) es un emulador de terminal multiplataforma de consumo mínimo de recursos y acelerado por GPU, escrito íntegramente en Rust (Edition 2024, v0.0.3, doble licencia `MIT OR Apache-2.0`), con multiplexación persistente de sesiones, SSH/SFTP integrado y sincronización cifrada de extremo a extremo (E2EE) en tiempo real.

- **Arquitectura principal (workspace de 12 crates)**:
  - **Motor VT (`phantom-vt`)**: Analizador VT500 con ruta rápida ASCII mediante SIMD, celdas compactas de 8 bytes, historial paginado de 64 filas con compresión LZ4 en frío, búsqueda incremental literal y por expresiones regulares sobre páginas comprimidas, soporte CJK/grafemas, hipervínculos, zonas semánticas de prompt y protocolos de teclado y gráficos de Kitty.
  - **Renderizador GPU e interfaz (`phantom-gpu`, `phantom-ui`)**: Basado en `wgpu` 31, shaders WGSL y `cosmic-text`/`swash` con atlas de glifos bajo demanda (512×512 hasta 2048×2048); incluye paneles divididos, desplazamiento con animación de resorte, paleta de comandos, barra de búsqueda, selector de sesiones, HUD inspector y barra táctil móvil.
  - **Configuración (`phantom-config`)**: Paridad con las 211 claves de configuración de Ghostty 1.4.0 y soporte TOML, temas integrados y recarga en caliente.
  - **PTY local y SSH/SFTP (`phantom-pty`, `phantom-ssh`)**: PTY local multiplataforma con integración de shell, más cliente SSH2/SFTP asíncrono en Rust puro (`russh`, `russh-sftp`) con verificación `known_hosts`.
  - **Sincronización E2EE y demonio (`phantom-sync`, `phantom-mux`, `phantomd`)**: Cifrado con Ed25519, X25519, HKDF-SHA256 y ChaCha20-Poly1305 sobre QUIC (puerto por defecto `7420`) con respaldo WebSocket (`7421`), combinando un almacén CRDT basado en HLC y multiplexación persistente de sesiones locales y SSH.
- **Plataformas y distribución**: El flujo de CI genera paquetes para macOS (`arm64`/`x86_64` `.dmg` y `.tar.gz`), Linux (`x86_64`/`arm64` `.deb` y `.tar.gz`), Windows (`x86_64` `.zip`), Android (`.apk` universal) e iOS (`XCFramework`, `.ipa` sin firmar y `.app` para simulador).

---

## العربية

<table>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/desktop-workspace.png" alt="مساحة عمل مقسّمة ولوحة فحص الطرفية (HUD)" width="100%" />
      <br />
      <sub>مساحة عمل مقسّمة ولوحة فحص الطرفية (HUD)</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/command-palette-search.png" alt="لوحة الأوامر والبحث بالتعابير النمطية في السجل" width="100%" />
      <br />
      <sub>لوحة الأوامر والبحث بالتعابير النمطية في السجل</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/session-ssh-switcher.png" alt="مضاعِف جلسات E2EE ومبدّل مضيفي SSH" width="100%" />
      <br />
      <sub>مضاعِف جلسات E2EE ومبدّل مضيفي SSH</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/mobile-terminal.png" alt="طرفية الأجهزة المحمولة وشريط مفاتيح اللمس" width="160" />
      <br />
      <sub>طرفية الأجهزة المحمولة وشريط مفاتيح اللمس</sub>
    </td>
  </tr>
</table>

**Phantom** (المستودع `ghostty-rust`) هو محاكي طرفية متعدد المنصات، فائق الانخفاض في استهلاك الموارد، ومسرَّع بوحدة معالجة الرسومات (GPU)، مكتوب بالكامل بلغة Rust (إصدار Edition 2024، النسخة v0.0.3، بترخيص مزدوج `MIT OR Apache-2.0`)، ويضم مضاعفة جلسات مستمرة، وعميل SSH/SFTP مدمجاً، ومزامنة فورية مشفَّرة من طرف إلى طرف (E2EE).

- **البنية الأساسية (مساحة عمل Cargo من 12 حزمة)**:
  - **محرك الطرفية (`phantom-vt`)**: محلل VT500 بمسار سريع لـ ASCII عبر SIMD، وخلايا مدمجة بحجم 8 بايت، وسجل تمرير مقسّم إلى صفحات من 64 سطراً مع ضغط LZ4 للصفحات الباردة، وبحث تزايدي (نصي أو بالتعابير النمطية) عبر السجل المضغوط، ودعم أحرف CJK والعريضة، والروابط التشعبية، ومناطق الأوامر الدلالية، وبروتوكولات لوحة المفاتيح والرسوميات الخاصة بـ Kitty.
  - **التصيير بالرسوميات والواجهة (`phantom-gpu`، `phantom-ui`)**: مبني على `wgpu` 31 ومظللات WGSL ومكتبة `cosmic-text`/`swash` مع أطلس حروف يتوسع عند الطلب (من 512×512 حتى 2048×2048)؛ ويوفر تقسيم النوافذ، وتمريرًا بحركة نابضية، ولوحة أوامر، وشريط بحث، ومبدل جلسات، وواجهة فحص (HUD)، وشريط لمس للأجهزة المحمولة.
  - **الإعدادات والسمات (`phantom-config`)**: متوافق مع مفاتيح إعدادات Ghostty 1.4.0 البالغ عددها 211 مفتاحاً إلى جانب ملفات TOML، مع سمات مدمجة وإعادة تحميل فوري عند تعديل الملفات.
  - **الطرفية المحلية وSSH/SFTP (`phantom-pty`، `phantom-ssh`)**: تشغيل PTY محلي متعدد المنصات مع تكامل الصدفة (Shell)، إضافةً إلى عميل SSH2/SFTP غير متزامن مكتوب بالكامل بلغة Rust (`russh` و`russh-sftp`) مع التحقق من `known_hosts`.
  - **المزامنة المشفّرة والخدمة الخلفية (`phantom-sync`، `phantom-mux`، `phantomd`)**: يستخدم Ed25519 وX25519 وHKDF-SHA256 وChaCha20-Poly1305 عبر QUIC (المنفذ الافتراضي `7420`) مع خيار بديل عبر WebSocket (`7421`)، ويجمع بين مخزن حالة CRDT يعتمد على HLC ومضاعفة جلسات محلية وSSH مستمرة.
- **المنصات المدعومة والإصدارات**: يبني خط CI حزم الإصدار لأنظمة macOS (`arm64`/`x86_64` بصيغتي `.dmg` و`.tar.gz`) وLinux (`x86_64`/`arm64` بصيغتي `.deb` و`.tar.gz`) وWindows (`x86_64` بصيغة `.zip`) وAndroid (`.apk` شامل) وiOS (`XCFramework` و`.ipa` غير موقّع وتطبيق للمحاكي).

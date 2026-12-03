//! Установщик ORVYN.
//!
//! Кладёт браузер в выбранную папку (по умолчанию %LOCALAPPDATA%\Programs\ORVYN),
//! создаёт ярлыки и запись в «Установка и удаление программ». Права администратора
//! не нужны, если ставить в папку пользователя.
//!
//! Запуск:  OrvynSetup.exe                 — установить и открыть
//!          OrvynSetup.exe --dir D:\ORVYN  — установить в указанную папку
//!          OrvynSetup.exe --lang en       — английский интерфейс
//!          OrvynSetup.exe --uninstall     — удалить

#![windows_subsystem = "windows"]

use std::env;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// Не показывать консольные окна у дочерних процессов установщика.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

trait Silent {
    fn silent(&mut self) -> &mut Command;
}

impl Silent for Command {
    fn silent(&mut self) -> &mut Command {
        self.creation_flags(CREATE_NO_WINDOW)
    }
}

static PAYLOAD: &[u8] = include_bytes!("../browser.exe");
static LOADER_PAYLOAD: &[u8] = include_bytes!("../WebView2Loader.dll");
/// Имя файла загрузчика WebView2. Windows ищет его рядом с exe.
const LOADER_NAME: &str = "WebView2Loader.dll";

const APP_NAME: &str = "ORVYN";
const VERSION: &str = "1.3.1";
const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\ORVYN";
const UNINSTALL_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\ORVYN";

/// Прошлые имена: чистим при установке, чтобы не осталось двух копий.
const LEGACY_NAMES: [&str; 3] = ["ORBIT", "Endervasya", "RustBrowser"];
/// Файлы, которые должны остаться в папке установки после обновления.
const KEEP_FILES: [&str; 3] = ["ORVYN.exe", LOADER_NAME, "Uninstall.exe"];

const AGREEMENT: &str = r#"ПОЛЬЗОВАТЕЛЬСКОЕ СОГЛАШЕНИЕ ORVYN
Версия 1.3, редакция от 3 декабря 2026 года

Пожалуйста, прочитай это соглашение перед установкой и использованием ORVYN. Устанавливая или используя браузер, ты подтверждаешь, что прочитал, понял и принимаешь его условия. Если не согласен — не устанавливай и не используй ORVYN.

1. ОБЩИЕ ПОЛОЖЕНИЯ
1.1. ORVYN — бесплатный браузер для Windows, который работает на движке Microsoft WebView2. ORVYN не является продуктом Google, Microsoft, Cloudflare или иной компании, упомянутой в соглашении.
1.2. Соглашение заключается между тобой (Пользователь) и командой разработчиков ORVYN (Разработчики). Оно не создаёт отношений агентства, партнёрства, трудовых или представительских отношений.
1.3. ORVYN — нейтральный технический инструмент. Разработчики не управляют действиями Пользователя, не проверяют и не одобряют сайты, файлы и контент, которые он открывает, и не являются стороной отношений между Пользователем и третьими лицами.
1.4. Используя ORVYN, ты подтверждаешь, что обладаешь необходимой дееспособностью. Если ты несовершеннолетний, используй браузер с согласия родителя или законного представителя.

2. ЛИЦЕНЗИЯ
2.1. Разработчики предоставляют тебе бесплатную, неисключительную, непередаваемую и отзывную лицензию на использование ORVYN в личных и рабочих целях на принадлежащих тебе устройствах.
2.2. Ты не вправе продавать, сдавать в аренду, перепродавать ORVYN под другим именем или выдавать изменённую сборку за официальную.
2.3. Ты не вправе обходить технические ограничения ORVYN, если это прямо не разрешено законом.
2.4. Лицензия действует, пока ты соблюдаешь соглашение. При нарушении Разработчики могут прекратить поддержку и распространение твоей копии, но это не лишает тебя прав, которые нельзя ограничить по закону.

3. ИСПОЛЬЗОВАНИЕ ORVYN
3.1. ORVYN можно использовать для доступа к сайтам, работы с почтой и документами, учёбы, просмотра видео, общения и других законных задач.
3.2. Ты сам отвечаешь за свои действия, вводимые данные, скачанные файлы и последствия использования браузера.
3.3. Запрещено использовать ORVYN для нарушения закона, прав других людей, распространения вредоносных файлов, фишинга, мошенничества, спама, взлома, обхода чужих систем защиты и иных противоправных действий.
3.4. Запрещено использовать ORVYN для атак, массовых автоматизированных действий, которые нарушают работу сайтов, или для обхода платного доступа и подписок.
3.5. Ты не вправе выдавать себя за Разработчиков, распространять изменённые версии под именем ORVYN или вводить пользователей в заблуждение относительно происхождения браузера.

4. ВНЕШНИЕ СЕРВИСЫ И САЙТЫ
4.1. ORVYN открывает сторонние сайты. Они работают по своим правилам, могут собирать данные, показывать рекламу и требовать согласия. Разработчики не контролируют их содержание и не отвечают за него.
4.2. ORVYN AI использует публичный бесплатный API Pollinations. Запросы уходят в интернет только когда ты сам открываешь AI и отправляешь сообщение. У сервиса есть лимиты, перерывы и ограничения; ответы могут быть неточными. Действуют правила Pollinations.
4.3. Перевод страниц открывает Google Translate в новой вкладке. Действуют правила Google.
4.4. WARP — официальный клиент Cloudflare. ORVYN только показывает состояние и управляет подключением через warp-cli; собственных VPN-серверов у ORVYN нет. Действуют правила Cloudflare.
4.5. Браузер работает на WebView2 и Windows. Действуют условия Microsoft.
4.6. ORVYN не является стороной отношений между тобой и внешними сервисами. Претензии к ним предъявляются по их правилам.

5. ДАННЫЕ И ПРИВАТНОСТЬ
5.1. Настройки, история, закладки, сессии, userscripts и профиль WebView2 хранятся локально в %APPDATA%\Orvyn.
5.2. Пароли хранятся в локальном зашифрованном сейфе (Argon2id + AES-256-GCM). Мастер-пароль не передаётся Разработчикам и не восстанавливается. Если забыть мастер-пароль, открыть сейф невозможно.
5.3. ORVYN не создаёт аккаунтов, не собирает телеметрию и не отправляет историю на серверы Разработчиков.
5.4. Ты сам делаешь резервные копии и отвечаешь за сохранность профиля. Удаление vault.json или папки профиля удаляет данные без возможности восстановления.
5.5. Не отправляй в AI, перевод и другие внешние сервисы пароли, ключи, документы и личные данные, если не понимаешь, куда они уходят.

6. РЕКЛАМА, ЗАЩИТА И СКРИПТЫ
6.1. ORVYN блокирует рекламу и трекеры, но не гарантирует стопроцентную блокировку. Сайты могут менять разметку, тогда защита может работать хуже.
6.2. Встроенная защита не заменяет антивирус и здравый смысл. Не вводи данные на подозрительных сайтах.
6.3. WebView2 не поддерживает Chrome-расширения. Вместо них ORVYN запускает userscripts из папки профиля.
6.4. Userscripts могут менять страницы и читать их содержимое. Устанавливай только те, которым доверяешь. Разработчики не отвечают за сторонние скрипты.

7. ОБНОВЛЕНИЯ
7.1. Новые версии ORVYN устанавливаются вручную через установщик. Разработчики не обязаны выпускать обновления, поддерживать старые версии или обеспечивать работу сторонних сайтов и сервисов.
7.2. Перед установкой новой версии закрой браузер. Установщик может закрыть запущенный ORVYN, удалить старые версии ORVYN/ORBIT и перенести профиль.

8. ОТКАЗ ОТ ГАРАНТИЙ
8.1. ORVYN предоставляется «как есть» и «как доступно». В пределах, разрешённых законом, Разработчики не дают гарантий бесперебойной работы, отсутствия ошибок, совместимости со всеми сайтами, сохранности данных и пригодности для конкретных целей.
8.2. Ты используешь ORVYN добровольно и на свой риск.

9. ОГРАНИЧЕНИЕ ОТВЕТСТВЕННОСТИ
9.1. В пределах, разрешённых законом, Разработчики не несут ответственности за косвенные, случайные, особые и штрафные убытки, потерю данных, прибыли или деловой репутации, возникшие из-за использования или невозможности использования ORVYN.
9.2. Разработчики не отвечают за действия третьих лиц, содержание сайтов, работу внешних сервисов, скачанные файлы и противоправное использование браузера Пользователем.
9.3. Если Пользователь нарушил закон или права третьих лиц с помощью ORVYN, он урегулирует претензии и возместит ущерб самостоятельно. Если из-за такого нарушения претензии предъявят Разработчикам, Пользователь возмещает им документально подтверждённые убытки и расходы.
9.4. Ничто в соглашении не ограничивает ответственность, которую нельзя ограничить по закону, и не лишает Пользователя обязательных прав, предусмотренных законодательством о защите прав потребителей.

10. ПРЕКРАЩЕНИЕ
10.1. Ты можешь в любой момент прекратить использование ORVYN и удалить его через «Параметры → Приложения» или ярлык удаления.
10.2. Разработчики могут прекратить распространение и поддержку ORVYN. Это не влияет на уже возникшие обязательства и права, которые нельзя ограничить.
10.3. Пункты об отказе от гарантий, ограничении ответственности, возмещении убытков и границах участия сохраняют силу после прекращения использования.

11. ИЗМЕНЕНИЯ СОГЛАШЕНИЯ
11.1. Соглашение может обновляться. Новая редакция показывается при следующей установке.
11.2. Продолжая использовать ORVYN после обновления, ты принимаешь новую редакцию. Если не принимаешь — не устанавливай обновление и прекрати использование.
11.3. Если какой-то пункт признают недействительным, остальные пункты продолжают действовать. Бездействие Разработчиков не является отказом от права требовать соблюдения соглашения.

12. ПРИМЕНИМОЕ ПРАВО И СПОРЫ
12.1. К соглашению применяются обязательные нормы законодательства, которые нельзя изменить договором.
12.2. Споры между Пользователем и Разработчиками решаются путём переговоров, а если договориться не удалось — в компетентном суде по правилам применимого законодательства.
12.3. Споры между Пользователем и третьими лицами решаются без участия Разработчиков.

13. КОНТАКТЫ
13.1. Проект: ORVYN. Автор идеи: Ваня (Собака). Разработчики указаны в разделе «О браузере».
13.2. По вопросам соглашения используй контакты, указанные в разделе «О браузере» или в описании релиза.

Нажимая «Установить» с отмеченным пунктом, ты подтверждаешь, что прочитал и принимаешь это соглашение и политику использования.
"#;

const POLICY: &str = r#"ПОЛИТИКА ИСПОЛЬЗОВАНИЯ ORVYN
Версия 1.3, редакция от 3 декабря 2026 года

1. НАЗНАЧЕНИЕ
1.1. ORVYN — инструмент для доступа к сайтам и работы в интернете. Эта политика описывает, что можно и нельзя делать при использовании браузера.
1.2. Используя ORVYN, ты соглашаешься соблюдать политику и законы своей страны.
1.3. ORVYN — нейтральный технический инструмент. Разработчики не контролируют, какие сайты открывает пользователь и что он там делает, и не являются стороной отношений между пользователем и третьими лицами.

2. РАЗРЕШЁННОЕ ИСПОЛЬЗОВАНИЕ
2.1. Личные и рабочие задачи, учёба, просмотр сайтов, работа с почтой и документами.
2.2. Настройка блокировки рекламы, паролей, оформления и других функций под себя.
2.3. Установка собственных userscripts, если они не нарушают закон и права других людей.

3. ЗАПРЕЩЕНО
3.1. Нарушать закон и права других людей, распространять вредоносные файлы и фишинг.
3.2. Использовать ORVYN для атак, взлома, обхода чужих систем защиты, массового спама и мошенничества.
3.3. Выдавать изменённую сборку ORVYN за официальную или продавать её под другим именем.
3.4. Обходить ограничения внешних сервисов (AI, перевод, WARP) и использовать их для запрещённых действий.

4. ДАННЫЕ И СЕКРЕТЫ
4.1. Не отправляй в ORVYN AI и сторонние сервисы пароли, ключи, документы и личные данные, если не понимаешь, куда они уходят.
4.2. Мастер-пароль сейфа и резервные копии храни сам. Разработчики не могут их восстановить.

5. AI, ПЕРЕВОД И WARP
5.1. AI и перевод — внешние бесплатные сервисы. Их ответы могут быть неточными, а работа — непостоянной.
5.2. WARP — официальный клиент Cloudflare. Используй его по правилам Cloudflare.
5.3. Блокировка рекламы не даёт права обходить платный доступ, подписки и защиту сайтов.

6. ОТВЕТСТВЕННОСТЬ
6.1. За свои действия и скачанные файлы отвечаешь ты.
6.2. Разработчики не проверяют и не одобряют сайты, файлы и действия пользователей, не модерируют их и не участвуют в спорах между пользователем и третьими лицами.
6.3. Если пользователь нарушил закон или права третьих лиц, он урегулирует претензии и возместит ущерб самостоятельно. Разработчики не являются стороной таких отношений.
6.4. Разработчики могут прекратить поддержку версии, но не обязаны обеспечивать работу сторонних сайтов и сервисов.
6.5. Нарушение политики — основание не помогать с такой установкой и не гарантировать её работу.
6.6. Ничто в этой политике не ограничивает ответственность, которую нельзя ограничить по закону.

7. ИЗМЕНЕНИЯ
7.1. Политика может обновляться. Новая редакция показывается при следующей установке.
7.2. Продолжая пользоваться ORVYN после обновления, ты принимаешь новую редакцию.

Нажимая «Установить» с отмеченным пунктом, ты подтверждаешь, что прочитал и принимаешь пользовательское соглашение и эту политику.
"#;

const AGREEMENT_EN: &str = r#"ORVYN USER AGREEMENT
Version 1.3, dated December 3, 2026

Please read this agreement before installing and using ORVYN. By installing or using the browser, you confirm that you have read, understood and accept its terms. If you do not agree, do not install or use ORVYN.

1. GENERAL
1.1. ORVYN is a free browser for Windows built on the Microsoft WebView2 engine. ORVYN is not a product of Google, Microsoft, Cloudflare or any other company mentioned in this agreement.
1.2. This agreement is between you (the User) and the ORVYN development team (the Developers). It does not create an agency, partnership, employment or representation relationship.
1.3. ORVYN is a neutral technical tool. The Developers do not control the User's actions, do not review or endorse the sites, files and content the User opens, and are not a party to the relationship between the User and third parties.
1.4. By using ORVYN, you confirm that you have the required legal capacity. If you are a minor, use the browser with the consent of a parent or legal guardian.

2. LICENSE
2.1. The Developers grant you a free, non-exclusive, non-transferable and revocable license to use ORVYN for personal and work purposes on devices you own.
2.2. You may not sell, rent, resell ORVYN under another name, or present a modified build as the official one.
2.3. You may not bypass technical restrictions of ORVYN unless expressly permitted by law.
2.4. The license remains in effect while you comply with this agreement. In case of violation, the Developers may stop supporting and distributing your copy, but this does not deprive you of rights that cannot be limited by law.

3. USE OF ORVYN
3.1. ORVYN may be used to access websites, work with mail and documents, study, watch videos, communicate and perform other lawful tasks.
3.2. You are responsible for your actions, the data you enter, the files you download and the consequences of using the browser.
3.3. It is prohibited to use ORVYN to violate the law, the rights of others, distribute malicious files, phishing, fraud, spam, hacking, bypassing other systems' protection or other unlawful actions.
3.4. It is prohibited to use ORVYN for attacks, mass automated actions that disrupt websites, or bypassing paid access and subscriptions.
3.5. You may not impersonate the Developers, distribute modified versions under the ORVYN name, or mislead users about the origin of the browser.

4. EXTERNAL SERVICES AND SITES
4.1. ORVYN opens third-party sites. They operate under their own rules, may collect data, show ads and require consent. The Developers do not control their content and are not responsible for it.
4.2. ORVYN AI uses the public free Pollinations API. Requests go online only when you open AI and send a message. The service has limits, interruptions and restrictions; answers may be inaccurate. Pollinations rules apply.
4.3. Page translation opens Google Translate in a new tab. Google rules apply.
4.4. WARP is the official Cloudflare client. ORVYN only displays status and controls the connection via warp-cli; ORVYN has no VPN servers of its own. Cloudflare rules apply.
4.5. The browser runs on WebView2 and Windows. Microsoft terms apply.
4.6. ORVYN is not a party to the relationship between you and external services. Claims against them are made under their rules.

5. DATA AND PRIVACY
5.1. Settings, history, bookmarks, sessions, userscripts and the WebView2 profile are stored locally in %APPDATA%\Orvyn.
5.2. Passwords are stored in a local encrypted vault (Argon2id + AES-256-GCM). The master password is not transferred to the Developers and cannot be recovered. If you forget the master password, the vault cannot be opened.
5.3. ORVYN does not create accounts, does not collect telemetry and does not send history to the Developers' servers.
5.4. You make backups and are responsible for the safety of the profile. Deleting vault.json or the profile folder deletes data without the possibility of recovery.
5.5. Do not send passwords, keys, documents and personal data to AI, translation and other external services unless you understand where they go.

6. ADS, PROTECTION AND SCRIPTS
6.1. ORVYN blocks ads and trackers but does not guarantee 100% blocking. Sites may change their markup, and protection may work worse.
6.2. Built-in protection does not replace antivirus and common sense. Do not enter data on suspicious sites.
6.3. WebView2 does not support Chrome extensions. Instead, ORVYN runs userscripts from the profile folder.
6.4. Userscripts can modify pages and read their content. Install only those you trust. The Developers are not responsible for third-party scripts.

7. UPDATES
7.1. New versions of ORVYN are installed manually via the installer. The Developers are not obliged to release updates, support old versions or ensure the operation of third-party sites and services.
7.2. Close the browser before installing a new version. The installer may close a running ORVYN, remove old ORVYN/ORBIT versions and migrate the profile.

8. DISCLAIMER OF WARRANTIES
8.1. ORVYN is provided "as is" and "as available". To the extent permitted by law, the Developers make no warranties of uninterrupted operation, absence of errors, compatibility with all sites, data safety or fitness for particular purposes.
8.2. You use ORVYN voluntarily and at your own risk.

9. LIMITATION OF LIABILITY
9.1. To the extent permitted by law, the Developers are not liable for indirect, incidental, special and punitive damages, loss of data, profits or business reputation arising from the use or inability to use ORVYN.
9.2. The Developers are not responsible for the actions of third parties, the content of sites, the operation of external services, downloaded files or unlawful use of the browser by the User.
9.3. If the User violates the law or the rights of third parties using ORVYN, the User settles claims and compensates damages independently. If claims are made against the Developers because of such violation, the User reimburses documented losses and expenses.
9.4. Nothing in this agreement limits liability that cannot be limited by law or deprives the User of mandatory rights provided by consumer protection law.

10. TERMINATION
10.1. You may stop using ORVYN at any time and delete it via "Settings → Apps" or the uninstall shortcut.
10.2. The Developers may stop distributing and supporting ORVYN. This does not affect obligations and rights that have already arisen and cannot be limited.
10.3. The clauses on warranty disclaimer, limitation of liability, damages and the boundaries of participation remain in force after termination of use.

11. CHANGES TO THE AGREEMENT
11.1. The agreement may be updated. The new version is shown at the next installation.
11.2. By continuing to use ORVYN after the update, you accept the new version. If you do not accept it, do not install the update and stop using it.
11.3. If any clause is found invalid, the remaining clauses continue to apply. The Developers' inaction is not a waiver of the right to require compliance with the agreement.

12. APPLICABLE LAW AND DISPUTES
12.1. Mandatory rules of law that cannot be changed by contract apply to the agreement.
12.2. Disputes between the User and the Developers are resolved through negotiations, and if no agreement is reached, in a competent court under applicable law.
12.3. Disputes between the User and third parties are resolved without the participation of the Developers.

13. CONTACTS
13.1. Project: ORVYN. Idea author: Ivan (Sobaka). The Developers are listed in the "About the browser" section.
13.2. For agreement questions, use the contacts listed in the "About the browser" section or in the release description.

By clicking "Install" with the checkbox ticked, you confirm that you have read and accept this agreement and the usage policy.
"#;

const POLICY_EN: &str = r#"ORVYN USAGE POLICY
Version 1.3, dated December 3, 2026

1. PURPOSE
1.1. ORVYN is a tool for accessing websites and working on the internet. This policy describes what you may and may not do when using the browser.
1.2. By using ORVYN, you agree to follow this policy and the laws of your country.
1.3. ORVYN is a neutral technical tool. The Developers do not control which sites the user opens or what the user does there, and are not a party to the relationship between the user and third parties.

2. PERMITTED USE
2.1. Personal and work tasks, study, browsing websites, working with mail and documents.
2.2. Configuring ad blocking, passwords, appearance and other features for yourself.
2.3. Installing your own userscripts if they do not violate the law or the rights of others.

3. PROHIBITED
3.1. Violating the law and the rights of others, distributing malicious files and phishing.
3.2. Using ORVYN for attacks, hacking, bypassing other systems' protection, mass spam and fraud.
3.3. Presenting a modified ORVYN build as official or selling it under another name.
3.4. Bypassing the restrictions of external services (AI, translation, WARP) and using them for prohibited actions.

4. DATA AND SECRETS
4.1. Do not send passwords, keys, documents and personal data to ORVYN AI and third-party services unless you understand where they go.
4.2. Keep the vault master password and backups yourself. The Developers cannot recover them.

5. AI, TRANSLATION AND WARP
5.1. AI and translation are external free services. Their answers may be inaccurate, and their operation may be unstable.
5.2. WARP is the official Cloudflare client. Use it under Cloudflare's rules.
5.3. Ad blocking does not give the right to bypass paid access, subscriptions or website protection.

6. RESPONSIBILITY
6.1. You are responsible for your actions and downloaded files.
6.2. The Developers do not review or endorse sites, files and user actions, do not moderate them and do not participate in disputes between the user and third parties.
6.3. If the user violates the law or the rights of third parties, the user settles claims and compensates damages independently. The Developers are not a party to such relations.
6.4. The Developers may stop supporting a version but are not obliged to ensure the operation of third-party sites and services.
6.5. Violation of the policy is grounds for not helping with such installation and not guaranteeing its operation.
6.6. Nothing in this policy limits liability that cannot be limited by law.

7. CHANGES
7.1. The policy may be updated. The new version is shown at the next installation.
7.2. By continuing to use ORVYN after the update, you accept the new version.

By clicking "Install" with the checkbox ticked, you confirm that you have read and accept the user agreement and this policy.
"#;

static AGREED: AtomicBool = AtomicBool::new(false);
static CHECKED: AtomicBool = AtomicBool::new(false);
static ERROR: Mutex<Option<String>> = Mutex::new(None);
static INSTALL_PATH: Mutex<String> = Mutex::new(String::new());
static LANG: AtomicU8 = AtomicU8::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lang {
    Ru,
    En,
}

struct Texts {
    setup_suffix: &'static str,
    title: &'static str,
    version: &'static str,
    browser_for_windows: &'static str,
    agreement_label: &'static str,
    path_label: &'static str,
    accept: &'static str,
    install: &'static str,
    cancel: &'static str,
    browse: &'static str,
    browse_title: &'static str,
    theme_dark: &'static str,
    theme_light: &'static str,
    error_check: &'static str,
    error_empty: &'static str,
    error_absolute: &'static str,
    error_parent: &'static str,
    error_unsafe: &'static str,
    error_file: &'static str,
    error_not_empty: &'static str,
    error_create: &'static str,
    error_write: &'static str,
    agreement: &'static str,
    policy: &'static str,
    webview_missing: &'static str,
    install_failed: &'static str,
    install_path_failed: &'static str,
    startup_failed: &'static str,
    window_failed: &'static str,
    uninstall_done: &'static str,
    uninstall_no_dir: &'static str,
    uninstall_not_found: &'static str,
}

const RU: Texts = Texts {
    setup_suffix: "установка",
    title: "Установка ORVYN",
    version: "Версия",
    browser_for_windows: "браузер для Windows",
    agreement_label: "ПОЛЬЗОВАТЕЛЬСКОЕ СОГЛАШЕНИЕ И ПОЛИТИКА",
    path_label: "ПАПКА УСТАНОВКИ",
    accept: "Я принимаю пользовательское соглашение и политику использования",
    install: "Установить",
    cancel: "Отмена",
    browse: "Обзор…",
    browse_title: "Выберите папку для установки ORVYN",
    theme_dark: "Тёмная",
    theme_light: "Светлая",
    error_check: "Отметьте галочку, чтобы продолжить.",
    error_empty: "Укажите папку установки.",
    error_absolute: "Нужен полный путь, например D:\\ORVYN.",
    error_parent: "Путь не должен содержать «..».",
    error_unsafe: "Выберите отдельную папку, а не корень диска.",
    error_file: "По этому пути уже есть файл.",
    error_not_empty: "Папка не пустая. Выберите отдельную папку для ORVYN.",
    error_create: "Не удалось создать папку: ",
    error_write: "Нет доступа на запись: ",
    agreement: AGREEMENT,
    policy: POLICY,
    webview_missing: "Не удалось автоматически установить Microsoft Edge WebView2 Runtime.\n\nORVYN работает поверх него. Установите его вручную с официального сайта (бесплатно, один раз):\n\nhttps://go.microsoft.com/fwlink/p/?LinkId=2124703\n\nУстановка ORVYN продолжится.",
    install_failed: "Установка не удалась:\n\n",
    install_path_failed: "Не удалось установить ORVYN:\n\n",
    startup_failed: "Не удалось запустить установщик.",
    window_failed: "Не удалось открыть окно соглашения.",
    uninstall_done: "ORVYN удалён",
    uninstall_no_dir: "Не удалось определить папку установки ORVYN. Удаление отменено.",
    uninstall_not_found: "В папке {} не найдены файлы ORVYN.\nУдаление отменено, чтобы не стереть чужие файлы.",
};

const EN: Texts = Texts {
    setup_suffix: "Setup",
    title: "Install ORVYN",
    version: "Version",
    browser_for_windows: "browser for Windows",
    agreement_label: "USER AGREEMENT AND POLICY",
    path_label: "INSTALL FOLDER",
    accept: "I accept the user agreement and usage policy",
    install: "Install",
    cancel: "Cancel",
    browse: "Browse…",
    browse_title: "Choose a folder for ORVYN",
    theme_dark: "Dark",
    theme_light: "Light",
    error_check: "Tick the checkbox to continue.",
    error_empty: "Choose an install folder.",
    error_absolute: "Enter a full path, for example D:\\ORVYN.",
    error_parent: "The path must not contain \"..\".",
    error_unsafe: "Choose a dedicated folder, not a drive root.",
    error_file: "A file already exists at this path.",
    error_not_empty: "The folder is not empty. Choose a dedicated folder for ORVYN.",
    error_create: "Could not create the folder: ",
    error_write: "No write access: ",
    agreement: AGREEMENT_EN,
    policy: POLICY_EN,
    webview_missing: "Could not automatically install Microsoft Edge WebView2 Runtime.\n\nORVYN runs on it. Please install it manually from the official site (free, once):\n\nhttps://go.microsoft.com/fwlink/p/?LinkId=2124703\n\nORVYN setup will continue.",
    install_failed: "Installation failed:\n\n",
    install_path_failed: "Could not install ORVYN:\n\n",
    startup_failed: "Could not start the installer.",
    window_failed: "Could not open the agreement window.",
    uninstall_done: "ORVYN has been removed",
    uninstall_no_dir: "Could not find the ORVYN install folder. Uninstall cancelled.",
    uninstall_not_found: "No ORVYN files found in {}.\nUninstall cancelled to avoid deleting other files.",
};

fn set_lang(lang: Lang) {
    LANG.store(if lang == Lang::En { 1 } else { 0 }, Ordering::Relaxed);
}

fn t() -> &'static Texts {
    if LANG.load(Ordering::Relaxed) == 1 {
        &EN
    } else {
        &RU
    }
}

static DARK: AtomicBool = AtomicBool::new(true);
static EDIT_BRUSH: AtomicIsize = AtomicIsize::new(0);

fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

fn set_dark(dark: bool) {
    DARK.store(dark, Ordering::Relaxed);
}

#[derive(Clone, Copy)]
struct Colors {
    bg: u32,
    card: u32,
    border: u32,
    text: u32,
    subtitle: u32,
    muted: u32,
    secondary: u32,
    secondary_pressed: u32,
    secondary_text: u32,
    edit_bg: u32,
    edit_text: u32,
    check_border: u32,
    error: u32,
}

fn colors() -> Colors {
    if is_dark() {
        Colors {
            bg: rgb(24, 24, 27),
            card: rgb(32, 32, 36),
            border: rgb(52, 52, 58),
            text: rgb(245, 245, 247),
            subtitle: rgb(170, 170, 176),
            muted: rgb(154, 154, 160),
            secondary: rgb(44, 44, 49),
            secondary_pressed: rgb(36, 36, 41),
            secondary_text: rgb(245, 245, 247),
            edit_bg: rgb(38, 38, 43),
            edit_text: rgb(235, 235, 240),
            check_border: rgb(80, 80, 88),
            error: rgb(255, 99, 99),
        }
    } else {
        Colors {
            bg: rgb(245, 245, 247),
            card: rgb(255, 255, 255),
            border: rgb(229, 229, 234),
            text: rgb(29, 29, 31),
            subtitle: rgb(110, 110, 115),
            muted: rgb(142, 142, 147),
            secondary: rgb(236, 236, 239),
            secondary_pressed: rgb(219, 219, 224),
            secondary_text: rgb(29, 29, 31),
            edit_bg: rgb(255, 255, 255),
            edit_text: rgb(60, 60, 67),
            check_border: rgb(199, 199, 204),
            error: rgb(215, 0, 21),
        }
    }
}

fn reset_edit_brush() {
    let old = EDIT_BRUSH.swap(0, Ordering::Relaxed);
    if old != 0 {
        unsafe {
            DeleteObject(old as *mut std::ffi::c_void);
        }
    }
}

unsafe fn edit_brush() -> Hbrush {
    let existing = EDIT_BRUSH.load(Ordering::Relaxed);
    if existing != 0 {
        return existing as Hbrush;
    }
    let brush = CreateSolidBrush(colors().edit_bg);
    EDIT_BRUSH.store(brush as isize, Ordering::Relaxed);
    brush
}

/// COLORREF: 0x00BBGGRR.
fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

/// Геометрия окна соглашения. Считается один раз при создании контролов
/// и повторно используется в WM_PAINT, чтобы карточка и текст не разъезжались.
struct Layout {
    margin: i32,
    card_top: i32,
    card_bottom: i32,
    edit: Rect,
    check_y: i32,
    check_h: i32,
    error_y: i32,
    path_label_y: i32,
    path_rect: Rect,
    path_edit: Rect,
    browse_rect: Rect,
    lang_ru_rect: Rect,
    lang_en_rect: Rect,
    theme_dark_rect: Rect,
    theme_light_rect: Rect,
    btn_y: i32,
    btn_h: i32,
    btn_w: i32,
    cancel_w: i32,
    gap: i32,
}

fn layout_for(cw: i32, ch: i32, dpi: i32) -> Layout {
    let s = |v: i32| v * dpi / 96;
    let margin = s(28);
    let btn_h = s(40);
    let btn_w = s(152);
    let cancel_w = s(112);
    let gap = s(12);
    let bottom = s(24);
    let btn_y = ch - bottom - btn_h;
    let check_h = s(30);
    let check_y = btn_y - s(14) - check_h;
    let path_h = s(34);
    let path_y = check_y - s(12) - path_h;
    let path_label_y = path_y - s(20);
    let error_y = path_label_y - s(22);
    let card_top = s(96);
    let card_bottom = error_y - s(12);
    let edit = Rect {
        left: margin + s(16),
        top: card_top + s(38),
        right: cw - margin - s(16),
        bottom: card_bottom - s(14),
    };
    let browse_w = s(94);
    let path_rect = Rect {
        left: margin,
        top: path_y,
        right: cw - margin - browse_w - s(8),
        bottom: path_y + path_h,
    };
    let path_edit = Rect {
        left: path_rect.left + s(8),
        top: path_rect.top + s(5),
        right: path_rect.right - s(8),
        bottom: path_rect.bottom - s(5),
    };
    let browse_rect = Rect {
        left: path_rect.right + s(8),
        top: path_y,
        right: cw - margin,
        bottom: path_y + path_h,
    };
    let lang_w = s(44);
    let lang_h = s(28);
    let lang_gap = s(6);
    let lang_en_rect = Rect {
        left: cw - margin - lang_w,
        top: margin,
        right: cw - margin,
        bottom: margin + lang_h,
    };
    let lang_ru_rect = Rect {
        left: lang_en_rect.left - lang_gap - lang_w,
        top: margin,
        right: lang_en_rect.left - lang_gap,
        bottom: margin + lang_h,
    };
    let theme_w = s(82);
    let theme_gap = s(6);
    let theme_light_rect = Rect {
        left: lang_ru_rect.left - s(12) - theme_w,
        top: margin,
        right: lang_ru_rect.left - s(12),
        bottom: margin + lang_h,
    };
    let theme_dark_rect = Rect {
        left: theme_light_rect.left - theme_gap - theme_w,
        top: margin,
        right: theme_light_rect.left - theme_gap,
        bottom: margin + lang_h,
    };
    Layout {
        margin,
        card_top,
        card_bottom,
        edit,
        check_y,
        check_h,
        error_y,
        path_label_y,
        path_rect,
        path_edit,
        browse_rect,
        lang_ru_rect,
        lang_en_rect,
        theme_dark_rect,
        theme_light_rect,
        btn_y,
        btn_h,
        btn_w,
        cancel_w,
        gap,
    }
}

// IDOK/IDCANCEL: IsDialogMessage сам обрабатывает Enter и Escape.
const ID_INSTALL: i32 = 1;
const ID_CANCEL: i32 = 2;
const ID_CHECK: i32 = 101;
const ID_PATH_EDIT: i32 = 102;
const ID_BROWSE: i32 = 103;
const ID_LANG_RU: i32 = 104;
const ID_LANG_EN: i32 = 105;
const ID_AGREEMENT: i32 = 106;
const ID_THEME_DARK: i32 = 107;
const ID_THEME_LIGHT: i32 = 108;

type Hwnd = *mut std::ffi::c_void;
type Hinstance = *mut std::ffi::c_void;
type Hicon = *mut std::ffi::c_void;
type Hcursor = *mut std::ffi::c_void;
type Hbrush = *mut std::ffi::c_void;
type Hmenu = *mut std::ffi::c_void;
type Hfont = *mut std::ffi::c_void;
type Hdc = *mut std::ffi::c_void;
type Hpen = *mut std::ffi::c_void;

#[repr(C)]
struct PaintStruct {
    hdc: Hdc,
    f_erase: i32,
    rc_paint: Rect,
    f_restore: i32,
    f_inc_update: i32,
    rgb_reserved: [u8; 32],
}

#[repr(C)]
struct DrawItemStruct {
    ctl_type: u32,
    ctl_id: u32,
    item_id: u32,
    item_action: u32,
    item_state: u32,
    hwnd_item: Hwnd,
    hdc: Hdc,
    rc_item: Rect,
    item_data: usize,
}

#[repr(C)]
struct WndClassW {
    style: u32,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: Hinstance,
    h_icon: Hicon,
    h_cursor: Hcursor,
    hbr_background: Hbrush,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    w_param: usize,
    l_param: isize,
    time: u32,
    pt: Point,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct BrowseInfoW {
    hwnd_owner: Hwnd,
    pidl_root: *mut std::ffi::c_void,
    psz_display_name: *mut u16,
    lpsz_title: *const u16,
    ul_flags: u32,
    lpfn: Option<unsafe extern "system" fn(Hwnd, u32, isize, isize) -> i32>,
    l_param: isize,
    i_image: i32,
}

#[link(name = "user32")]
extern "system" {
    fn MessageBoxW(hwnd: Hwnd, text: *const u16, caption: *const u16, utype: u32) -> i32;
    fn RegisterClassW(class: *const WndClassW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Hwnd,
        menu: Hmenu,
        instance: Hinstance,
        param: *mut std::ffi::c_void,
    ) -> Hwnd;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
    fn UpdateWindow(hwnd: Hwnd) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    fn IsDialogMessageW(hwnd: Hwnd, msg: *const Msg) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostQuitMessage(code: i32);
    fn DestroyWindow(hwnd: Hwnd) -> i32;
    fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn SendMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn GetDlgItem(hwnd: Hwnd, id: i32) -> Hwnd;
    fn GetModuleHandleW(name: *const u16) -> Hinstance;
    fn LoadCursorW(instance: Hinstance, name: *const u16) -> Hcursor;
    fn LoadIconW(instance: Hinstance, name: *const u16) -> Hicon;
    fn AdjustWindowRect(rect: *mut Rect, style: u32, menu: i32) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
    fn SetProcessDPIAware() -> i32;
    fn SetFocus(hwnd: Hwnd) -> Hwnd;
    fn GetWindowTextW(hwnd: Hwnd, text: *mut u16, max: i32) -> i32;
    fn GetWindowTextLengthW(hwnd: Hwnd) -> i32;
    fn SetWindowTextW(hwnd: Hwnd, text: *const u16) -> i32;
    fn GetDC(hwnd: Hwnd) -> Hdc;
    fn ReleaseDC(hwnd: Hwnd, dc: Hdc) -> i32;
    fn BeginPaint(hwnd: Hwnd, paint: *mut PaintStruct) -> Hdc;
    fn EndPaint(hwnd: Hwnd, paint: *const PaintStruct) -> i32;
    fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
    fn SetBkColor(hdc: Hdc, color: u32) -> u32;
    fn DrawTextW(hdc: Hdc, text: *const u16, len: i32, rect: *mut Rect, flags: u32) -> i32;
}

#[link(name = "uxtheme")]
extern "system" {
    fn SetWindowTheme(hwnd: Hwnd, app: *const u16, id: *const u16) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        hkey: usize,
        subkey: *const u16,
        value: *const u16,
        flags: u32,
        ty: *mut u32,
        data: *mut std::ffi::c_void,
        size: *mut u32,
    ) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn SHBrowseForFolderW(info: *const BrowseInfoW) -> *mut std::ffi::c_void;
    fn SHGetPathFromIDListW(pidl: *const std::ffi::c_void, path: *mut u16) -> i32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *mut std::ffi::c_void, co_init: u32) -> i32;
    fn CoUninitialize();
    fn CoTaskMemFree(ptr: *mut std::ffi::c_void);
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(hwnd: Hwnd, attr: u32, value: *const i32, size: u32) -> i32;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike_out: u32,
        charset: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> Hfont;
    fn GetDeviceCaps(dc: Hdc, index: i32) -> i32;
    fn CreateSolidBrush(color: u32) -> Hbrush;
    fn CreatePen(style: i32, width: i32, color: u32) -> Hpen;
    fn DeleteObject(obj: *mut std::ffi::c_void) -> i32;
    fn SelectObject(dc: Hdc, obj: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn SetBkMode(dc: Hdc, mode: i32) -> i32;
    fn SetTextColor(dc: Hdc, color: u32) -> u32;
    fn FillRect(dc: Hdc, rect: *const Rect, brush: Hbrush) -> i32;
    fn RoundRect(dc: Hdc, left: i32, top: i32, right: i32, bottom: i32, w: i32, h: i32) -> i32;
    fn MoveToEx(dc: Hdc, x: i32, y: i32, prev: *mut Point) -> i32;
    fn LineTo(dc: Hdc, x: i32, y: i32) -> i32;
    fn GetStockObject(index: i32) -> Hbrush;
}

const WM_CREATE: u32 = 0x0001;
const WM_DESTROY: u32 = 0x0002;
const WM_CLOSE: u32 = 0x0010;
const WM_SETFONT: u32 = 0x0030;
const WM_COMMAND: u32 = 0x0111;
const WM_SETTEXT: u32 = 0x000C;
const WM_PAINT: u32 = 0x000F;
const WM_ERASEBKGND: u32 = 0x0014;
const WM_DRAWITEM: u32 = 0x002B;
const WM_CTLCOLOREDIT: u32 = 0x0133;
const WM_CTLCOLORSTATIC: u32 = 0x0138;
const EM_SETMARGINS: u32 = 0x00D3;

const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_VSCROLL: u32 = 0x0020_0000;
const WS_TABSTOP: u32 = 0x0001_0000;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_SYSMENU: u32 = 0x0008_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
const ES_MULTILINE: u32 = 0x0004;
const ES_AUTOVSCROLL: u32 = 0x0040;
const ES_READONLY: u32 = 0x0800;
const ES_AUTOHSCROLL: u32 = 0x0080;
const BS_OWNERDRAW: u32 = 0x000B;
const SW_SHOW: i32 = 5;

const BIF_RETURNONLYFSDIRS: u32 = 0x0001;
const BIF_EDITBOX: u32 = 0x0010;
const BIF_NEWDIALOGSTYLE: u32 = 0x0040;
const BFFM_INITIALIZED: u32 = 1;
const BFFM_SETSELECTIONW: u32 = 0x0467;
const COINIT_APARTMENTTHREADED: u32 = 0x2;
const HKEY_CURRENT_USER: usize = 0x8000_0001;
const RRF_RT_REG_SZ: u32 = 0x0000_0002;

const DT_LEFT: u32 = 0x0000;
const DT_CENTER: u32 = 0x0001;
const DT_VCENTER: u32 = 0x0004;
const DT_SINGLELINE: u32 = 0x0020;
const DT_NOPREFIX: u32 = 0x0800;
const DT_END_ELLIPSIS: u32 = 0x8000;
const ODS_SELECTED: u32 = 0x0001;
const ODS_FOCUS: u32 = 0x0010;
const TRANSPARENT: i32 = 1;
const HOLLOW_BRUSH: i32 = 5;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn message_box(parent: Hwnd, text: &str, caption: &str) {
    let t = wide(text);
    let c = wide(caption);
    unsafe {
        MessageBoxW(parent, t.as_ptr(), c.as_ptr(), 0x40);
    }
}

fn msg(text: &str) {
    message_box(std::ptr::null_mut(), text, APP_NAME);
}

fn set_error(text: &str) {
    if let Ok(mut e) = ERROR.lock() {
        *e = Some(text.to_string());
    }
}

fn clear_error() {
    if let Ok(mut e) = ERROR.lock() {
        *e = None;
    }
}

unsafe fn control_text(hwnd: Hwnd) -> String {
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

unsafe fn set_control_text(hwnd: Hwnd, text: &str) {
    let w = wide(text);
    SetWindowTextW(hwnd, w.as_ptr());
}

/// Подставляет %ПЕРЕМЕННЫЕ% в путь, чтобы можно было вставить
/// %LOCALAPPDATA%\Programs\ORVYN или %USERPROFILE%\ORVYN.
fn expand_env_vars(input: &str) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let name = &after[..end];
            if !name.is_empty() {
                if let Ok(value) = env::var(name) {
                    out.push_str(&value);
                    rest = &after[end + 1..];
                    continue;
                }
            }
            out.push('%');
            rest = after;
        } else {
            out.push('%');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Не даём установить/удалить корень диска или папку с данными профиля.
fn is_safe_install_dir(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    // Нужна хотя бы одна папка внутри диска: C:\ORVYN не разрешаем.
    if path.parent().is_none() || path.parent().and_then(|p| p.parent()).is_none() {
        return false;
    }
    if let Ok(appdata) = env::var("APPDATA") {
        let user_data = PathBuf::from(appdata).join("Orvyn");
        if path.starts_with(&user_data) || user_data.starts_with(path) {
            return false;
        }
    }
    true
}

/// Проверяет путь до установки: создаёт папку и пробует записать файл.
fn validate_install_path(raw: &str) -> Result<PathBuf, String> {
    let mut text = raw.trim().to_string();
    if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        text = text[1..text.len() - 1].to_string();
    }
    let text = expand_env_vars(text.trim());
    if text.is_empty() {
        return Err(t().error_empty.to_string());
    }
    let path = PathBuf::from(&text);
    if !path.is_absolute() {
        return Err(t().error_absolute.to_string());
    }
    if path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(t().error_parent.to_string());
    }
    if !is_safe_install_dir(&path) {
        return Err(t().error_unsafe.to_string());
    }
    if path.exists() {
        if !path.is_dir() {
            return Err(t().error_file.to_string());
        }
        let has_orvyn = path.join("ORVYN.exe").is_file()
            || path.join("Uninstall.exe").is_file()
            || path.join(LOADER_NAME).is_file();
        let empty = fs::read_dir(&path)
            .map(|mut it| it.next().is_none())
            .unwrap_or(false);
        if !empty && !has_orvyn {
            return Err(t().error_not_empty.to_string());
        }
    }
    fs::create_dir_all(&path).map_err(|e| format!("{}{e}", t().error_create))?;
    let probe = path.join(format!(".orvyn-write-test-{}", std::process::id()));
    if let Err(e) = fs::write(&probe, b"ok") {
        return Err(format!("{}{e}", t().error_write));
    }
    let _ = fs::remove_file(&probe);
    Ok(path)
}

/// Читает строковое значение из HKCU без разбора локализованного вывода reg.exe.
fn reg_string(subkey: &str, value: &str) -> Option<String> {
    unsafe {
        let sk = wide(subkey);
        let v = wide(value);
        let mut buf = [0u16; 1024];
        let mut size = (buf.len() * std::mem::size_of::<u16>()) as u32;
        let mut ty = 0u32;
        let rc = RegGetValueW(
            HKEY_CURRENT_USER,
            sk.as_ptr(),
            v.as_ptr(),
            RRF_RT_REG_SZ,
            &mut ty,
            buf.as_mut_ptr() as *mut std::ffi::c_void,
            &mut size,
        );
        if rc != 0 || size < 2 {
            return None;
        }
        let len = (size as usize / 2).saturating_sub(1).min(buf.len());
        let text = String::from_utf16_lossy(&buf[..len]);
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }
}

unsafe extern "system" fn browse_cb(hwnd: Hwnd, msg: u32, _lparam: isize, data: isize) -> i32 {
    if msg == BFFM_INITIALIZED {
        SendMessageW(hwnd, BFFM_SETSELECTIONW, 1, data);
    }
    0
}

fn browse_for_folder(owner: Hwnd, initial: &Path) -> Option<PathBuf> {
    unsafe {
        let hr = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
        let owned = hr >= 0;
        let title = wide(t().browse_title);
        let initial_text = initial.display().to_string();
        let initial_w = wide(&initial_text);
        let info = BrowseInfoW {
            hwnd_owner: owner,
            pidl_root: std::ptr::null_mut(),
            psz_display_name: std::ptr::null_mut(),
            lpsz_title: title.as_ptr(),
            ul_flags: BIF_RETURNONLYFSDIRS | BIF_EDITBOX | BIF_NEWDIALOGSTYLE,
            lpfn: Some(browse_cb),
            l_param: initial_w.as_ptr() as isize,
            i_image: 0,
        };
        let pidl = SHBrowseForFolderW(&info);
        if pidl.is_null() {
            if owned {
                CoUninitialize();
            }
            return None;
        }
        let mut buf = [0u16; 260];
        let ok = SHGetPathFromIDListW(pidl, buf.as_mut_ptr());
        CoTaskMemFree(pidl);
        if owned {
            CoUninitialize();
        }
        if ok == 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let text = String::from_utf16_lossy(&buf[..len]);
        if text.is_empty() {
            None
        } else {
            Some(PathBuf::from(text))
        }
    }
}

fn screen_dpi() -> i32 {
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        if dc.is_null() {
            return 96;
        }
        let dpi = GetDeviceCaps(dc, 88); // LOGPIXELSX
        ReleaseDC(std::ptr::null_mut(), dc);
        if (96..=480).contains(&dpi) {
            dpi
        } else {
            96
        }
    }
}

unsafe fn set_font(hwnd: Hwnd, font: Hfont) {
    if !hwnd.is_null() && !font.is_null() {
        SendMessageW(hwnd, WM_SETFONT, font as usize, 1);
    }
}

// ---------- современное оформление окна соглашения ----------
// Рисуем интерфейс сами: у стандартных Win32-кнопок и EDIT нет скруглений,
// а системный серый фон выглядит устаревшим. Текст соглашения остаётся
// настоящим EDIT-контролом, поэтому выделение, колесо и клавиатура работают.

unsafe fn make_font(px: i32, weight: i32, face: &str) -> Hfont {
    let f = wide(face);
    CreateFontW(
        -px.max(8),
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        f.as_ptr(),
    )
}

unsafe fn draw_text(dc: Hdc, text: &str, mut rc: Rect, color: u32, font: Hfont, flags: u32) {
    let old = SelectObject(dc, font as *mut std::ffi::c_void);
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, color);
    let w = wide(text);
    DrawTextW(dc, w.as_ptr(), -1, &mut rc, flags | DT_NOPREFIX);
    SelectObject(dc, old);
}

unsafe fn fill_rect(dc: Hdc, rc: Rect, color: u32) {
    let brush = CreateSolidBrush(color);
    FillRect(dc, &rc, brush);
    DeleteObject(brush as *mut std::ffi::c_void);
}

unsafe fn round_fill(dc: Hdc, rc: Rect, fill: u32, border: u32, radius: i32) {
    let brush = CreateSolidBrush(fill);
    let pen = CreatePen(0, 1, border);
    let old_brush = SelectObject(dc, brush as *mut std::ffi::c_void);
    let old_pen = SelectObject(dc, pen as *mut std::ffi::c_void);
    RoundRect(dc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    DeleteObject(brush as *mut std::ffi::c_void);
    DeleteObject(pen as *mut std::ffi::c_void);
}

unsafe fn round_outline(dc: Hdc, rc: Rect, color: u32, width: i32, radius: i32) {
    let brush = GetStockObject(HOLLOW_BRUSH);
    let pen = CreatePen(0, width.max(1), color);
    let old_brush = SelectObject(dc, brush as *mut std::ffi::c_void);
    let old_pen = SelectObject(dc, pen as *mut std::ffi::c_void);
    RoundRect(dc, rc.left, rc.top, rc.right, rc.bottom, radius, radius);
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    DeleteObject(pen as *mut std::ffi::c_void);
}

unsafe fn paint_client(hwnd: Hwnd, dc: Hdc) {
    let mut rc = Rect { left: 0, top: 0, right: 0, bottom: 0 };
    GetClientRect(hwnd, &mut rc);
    let dpi = screen_dpi();
    let s = |v: i32| v * dpi / 96;
    let l = layout_for(rc.right, rc.bottom, dpi);
    let c = colors();

    fill_rect(dc, rc, c.bg);

    // Знак приложения: синий скруглённый квадрат с буквой O.
    let badge = Rect {
        left: l.margin,
        top: l.margin,
        right: l.margin + s(48),
        bottom: l.margin + s(48),
    };
    round_fill(dc, badge, rgb(10, 124, 255), rgb(10, 124, 255), s(14));
    let f = make_font(s(26), 700, "Segoe UI Variable Display");
    draw_text(dc, "O", badge, rgb(255, 255, 255), f, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    DeleteObject(f as *mut std::ffi::c_void);

    let title = Rect {
        left: l.margin + s(62),
        top: l.margin + s(1),
        right: l.theme_dark_rect.left - s(12),
        bottom: l.margin + s(36),
    };
    let f = make_font(s(25), 600, "Segoe UI Variable Display");
    draw_text(
        dc,
        t().title,
        title,
        c.text,
        f,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    DeleteObject(f as *mut std::ffi::c_void);

    let sub = Rect {
        left: title.left,
        top: l.margin + s(36),
        right: title.right,
        bottom: l.margin + s(58),
    };
    let f = make_font(s(13), 400, "Segoe UI Variable Text");
    draw_text(
        dc,
        &format!("{} {VERSION} · {}", t().version, t().browser_for_windows),
        sub,
        c.subtitle,
        f,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    DeleteObject(f as *mut std::ffi::c_void);

    // Карточка с текстом: белая поверхность, тонкая граница и мягкий радиус.
    let card = Rect {
        left: l.margin,
        top: l.card_top,
        right: rc.right - l.margin,
        bottom: l.card_bottom,
    };
    round_fill(dc, card, c.card, c.border, s(16));
    let label = Rect {
        left: card.left + s(18),
        top: card.top + s(12),
        right: card.right - s(18),
        bottom: card.top + s(32),
    };
    let f = make_font(s(10), 600, "Segoe UI Variable Text");
    draw_text(
        dc,
        t().agreement_label,
        label,
        c.muted,
        f,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    DeleteObject(f as *mut std::ffi::c_void);

    // Ошибка показывается прямо в окне, без модального MessageBox.
    let error_text = ERROR.lock().ok().and_then(|g| g.clone());
    if let Some(text) = error_text {
        let err = Rect {
            left: l.margin,
            top: l.error_y,
            right: rc.right - l.margin,
            bottom: l.error_y + s(20),
        };
        let f = make_font(s(12), 500, "Segoe UI Variable Text");
        draw_text(
            dc,
            &text,
            err,
            c.error,
            f,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );
        DeleteObject(f as *mut std::ffi::c_void);
    }

    // Папка установки: подпись и белое поле, внутри которого лежит EDIT.
    let label_rc = Rect {
        left: l.margin,
        top: l.path_label_y,
        right: rc.right - l.margin,
        bottom: l.path_label_y + s(16),
    };
    let f = make_font(s(10), 600, "Segoe UI Variable Text");
    draw_text(
        dc,
        t().path_label,
        label_rc,
        c.muted,
        f,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    DeleteObject(f as *mut std::ffi::c_void);
    round_fill(dc, l.path_rect, c.edit_bg, c.border, s(8));
}

unsafe fn draw_button(dis: &DrawItemStruct, primary: bool, dpi: i32, label: &str) {
    let s = |v: i32| v * dpi / 96;
    let rc = dis.rc_item;
    let pressed = dis.item_state & ODS_SELECTED != 0;
    let focus = dis.item_state & ODS_FOCUS != 0;
    let c = colors();
    // Углы RoundRect не закрашиваются, а в DC остаётся светлый фон кнопки.
    fill_rect(dis.hdc, rc, c.bg);
    let (fill, fg) = if primary {
        (
            if pressed { rgb(0, 95, 204) } else { rgb(10, 124, 255) },
            rgb(255, 255, 255),
        )
    } else {
        (
            if pressed { c.secondary_pressed } else { c.secondary },
            c.secondary_text,
        )
    };
    round_fill(dis.hdc, rc, fill, fill, s(11));
    if focus {
        let inset = s(2);
        let ring = Rect {
            left: rc.left + inset,
            top: rc.top + inset,
            right: rc.right - inset,
            bottom: rc.bottom - inset,
        };
        round_outline(
            dis.hdc,
            ring,
            if primary { rgb(255, 255, 255) } else { rgb(10, 124, 255) },
            s(2),
            s(9),
        );
    }
    let f = make_font(s(14), 600, "Segoe UI Variable Text");
    draw_text(
        dis.hdc,
        label,
        rc,
        fg,
        f,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    DeleteObject(f as *mut std::ffi::c_void);
}

unsafe fn draw_lang_button(dis: &DrawItemStruct, lang: Lang, dpi: i32) {
    let s = |v: i32| v * dpi / 96;
    let active = match lang {
        Lang::Ru => LANG.load(Ordering::Relaxed) == 0,
        Lang::En => LANG.load(Ordering::Relaxed) == 1,
    };
    let c = colors();
    let fill = if active { rgb(10, 124, 255) } else { c.secondary };
    let fg = if active { rgb(255, 255, 255) } else { c.secondary_text };
    fill_rect(dis.hdc, dis.rc_item, c.bg);
    round_fill(dis.hdc, dis.rc_item, fill, fill, s(8));
    let f = make_font(s(11), 700, "Segoe UI Variable Text");
    draw_text(
        dis.hdc,
        if lang == Lang::Ru { "RU" } else { "EN" },
        dis.rc_item,
        fg,
        f,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    DeleteObject(f as *mut std::ffi::c_void);
}

unsafe fn draw_theme_button(dis: &DrawItemStruct, dark: bool, dpi: i32) {
    let s = |v: i32| v * dpi / 96;
    let active = is_dark() == dark;
    let c = colors();
    let fill = if active { rgb(10, 124, 255) } else { c.secondary };
    let fg = if active { rgb(255, 255, 255) } else { c.secondary_text };
    fill_rect(dis.hdc, dis.rc_item, c.bg);
    round_fill(dis.hdc, dis.rc_item, fill, fill, s(8));
    let f = make_font(s(11), 600, "Segoe UI Variable Text");
    draw_text(
        dis.hdc,
        if dark { t().theme_dark } else { t().theme_light },
        dis.rc_item,
        fg,
        f,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    DeleteObject(f as *mut std::ffi::c_void);
}

unsafe fn draw_check(dis: &DrawItemStruct, dpi: i32) {
    let s = |v: i32| v * dpi / 96;
    let rc = dis.rc_item;
    // BS_OWNERDRAW не стирает фон сам — иначе под строкой остаётся белая полоса.
    let c = colors();
    fill_rect(dis.hdc, rc, c.bg);
    let checked = CHECKED.load(Ordering::SeqCst);
    let focus = dis.item_state & ODS_FOCUS != 0;
    let box_size = s(22);
    // Отступ слева, чтобы кольцо фокуса (-2 px) не обрезалось краем контрола.
    let bx = rc.left + s(3);
    let by = rc.top + (rc.bottom - rc.top - box_size) / 2;
    let box_rc = Rect {
        left: bx,
        top: by,
        right: bx + box_size,
        bottom: by + box_size,
    };
    round_fill(
        dis.hdc,
        box_rc,
        if checked { rgb(10, 124, 255) } else { c.card },
        if checked { rgb(10, 124, 255) } else { c.check_border },
        s(6),
    );
    if checked {
        let pen = CreatePen(0, s(2).max(2), rgb(255, 255, 255));
        let old = SelectObject(dis.hdc, pen as *mut std::ffi::c_void);
        MoveToEx(dis.hdc, bx + s(5), by + s(11), std::ptr::null_mut());
        LineTo(dis.hdc, bx + s(9), by + s(15));
        LineTo(dis.hdc, bx + s(17), by + s(7));
        SelectObject(dis.hdc, old);
        DeleteObject(pen as *mut std::ffi::c_void);
    }
    if focus {
        let ring = Rect {
            left: bx - s(2),
            top: by - s(2),
            right: bx + box_size + s(2),
            bottom: by + box_size + s(2),
        };
        round_outline(dis.hdc, ring, rgb(10, 124, 255), s(2), s(8));
    }
    let label = Rect {
        left: bx + box_size + s(10),
        top: rc.top,
        right: rc.right,
        bottom: rc.bottom,
    };
    let f = make_font(s(13), 400, "Segoe UI Variable Text");
    draw_text(
        dis.hdc,
        t().accept,
        label,
        c.text,
        f,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    DeleteObject(f as *mut std::ffi::c_void);
}

unsafe fn create_agreement_controls(hwnd: Hwnd) {
    let mut rc = Rect { left: 0, top: 0, right: 0, bottom: 0 };
    GetClientRect(hwnd, &mut rc);
    let dpi = screen_dpi();
    let s = |v: i32| v * dpi / 96;
    let l = layout_for(rc.right, rc.bottom, dpi);
    let instance = GetModuleHandleW(std::ptr::null());

    // Текст соглашения: обычный read-only EDIT без рамки, внутри белой карточки.
    let edit_font = make_font(s(14), 400, "Segoe UI Variable Text");
    let edit = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        std::ptr::null(),
        WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_TABSTOP
            | ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL,
        l.edit.left,
        l.edit.top,
        l.edit.right - l.edit.left,
        l.edit.bottom - l.edit.top,
        hwnd,
        ID_AGREEMENT as isize as Hmenu,
        instance,
        std::ptr::null_mut(),
    );
    set_font(edit, edit_font);
    let pad = s(10) as isize;
    SendMessageW(edit, EM_SETMARGINS, 3, (pad << 16) | pad);
    SetWindowTheme(edit, wide(if is_dark() { "DarkMode_Explorer" } else { "Explorer" }).as_ptr(), std::ptr::null());
    let docs = format!(
        "{}\n\n{}\n\n{}",
        t().agreement,
        "-".repeat(72),
        t().policy
    );
    let agreement = wide(&docs.replace('\n', "\r\n"));
    SendMessageW(edit, WM_SETTEXT, 0, agreement.as_ptr() as isize);

    // Путь установки: EDIT без рамки внутри нарисованного скруглённого поля.
    let path_font = make_font(s(13), 400, "Segoe UI Variable Text");
    let path_edit = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        std::ptr::null(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL,
        l.path_edit.left,
        l.path_edit.top,
        l.path_edit.right - l.path_edit.left,
        l.path_edit.bottom - l.path_edit.top,
        hwnd,
        ID_PATH_EDIT as isize as Hmenu,
        instance,
        std::ptr::null_mut(),
    );
    set_font(path_edit, path_font);
    SendMessageW(path_edit, EM_SETMARGINS, 3, (s(4) as isize) << 16 | s(4) as isize);
    SetWindowTheme(path_edit, wide(if is_dark() { "DarkMode_Explorer" } else { "Explorer" }).as_ptr(), std::ptr::null());
    let initial = INSTALL_PATH
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    set_control_text(path_edit, &initial);

    let browse = CreateWindowExW(
        0,
        wide("BUTTON").as_ptr(),
        wide(t().browse).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
        l.browse_rect.left,
        l.browse_rect.top,
        l.browse_rect.right - l.browse_rect.left,
        l.browse_rect.bottom - l.browse_rect.top,
        hwnd,
        ID_BROWSE as isize as Hmenu,
        instance,
        std::ptr::null_mut(),
    );

    let lang_ru = CreateWindowExW(
        0,
        wide("BUTTON").as_ptr(),
        wide("RU").as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
        l.lang_ru_rect.left,
        l.lang_ru_rect.top,
        l.lang_ru_rect.right - l.lang_ru_rect.left,
        l.lang_ru_rect.bottom - l.lang_ru_rect.top,
        hwnd,
        ID_LANG_RU as isize as Hmenu,
        instance,
        std::ptr::null_mut(),
    );

    let lang_en = CreateWindowExW(
        0,
        wide("BUTTON").as_ptr(),
        wide("EN").as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
        l.lang_en_rect.left,
        l.lang_en_rect.top,
        l.lang_en_rect.right - l.lang_en_rect.left,
        l.lang_en_rect.bottom - l.lang_en_rect.top,
        hwnd,
        ID_LANG_EN as isize as Hmenu,
        instance,
        std::ptr::null_mut(),
    );

    let theme_dark = CreateWindowExW(
        0,
        wide("BUTTON").as_ptr(),
        wide(t().theme_dark).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
        l.theme_dark_rect.left,
        l.theme_dark_rect.top,
        l.theme_dark_rect.right - l.theme_dark_rect.left,
        l.theme_dark_rect.bottom - l.theme_dark_rect.top,
        hwnd,
        ID_THEME_DARK as isize as Hmenu,
        instance,
        std::ptr::null_mut(),
    );

    let theme_light = CreateWindowExW(
        0,
        wide("BUTTON").as_ptr(),
        wide(t().theme_light).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
        l.theme_light_rect.left,
        l.theme_light_rect.top,
        l.theme_light_rect.right - l.theme_light_rect.left,
        l.theme_light_rect.bottom - l.theme_light_rect.top,
        hwnd,
        ID_THEME_LIGHT as isize as Hmenu,
        instance,
        std::ptr::null_mut(),
    );

    // Галочка и кнопки рисуются вручную: BS_OWNERDRAW даёт скругления и свои цвета.
    let check = CreateWindowExW(
        0,
        wide("BUTTON").as_ptr(),
        wide(t().accept).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
        l.margin,
        l.check_y,
        rc.right - 2 * l.margin,
        l.check_h,
        hwnd,
        ID_CHECK as isize as Hmenu,
        instance,
        std::ptr::null_mut(),
    );

    let install = CreateWindowExW(
        0,
        wide("BUTTON").as_ptr(),
        wide(t().install).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
        rc.right - l.margin - l.btn_w,
        l.btn_y,
        l.btn_w,
        l.btn_h,
        hwnd,
        ID_INSTALL as isize as Hmenu,
        instance,
        std::ptr::null_mut(),
    );

    let cancel = CreateWindowExW(
        0,
        wide("BUTTON").as_ptr(),
        wide(t().cancel).as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
        rc.right - l.margin - l.btn_w - l.gap - l.cancel_w,
        l.btn_y,
        l.cancel_w,
        l.btn_h,
        hwnd,
        ID_CANCEL as isize as Hmenu,
        instance,
        std::ptr::null_mut(),
    );

    let _ = (
        check,
        install,
        cancel,
        path_edit,
        browse,
        lang_ru,
        lang_en,
        theme_dark,
        theme_light,
    );
    SetFocus(check);
    apply_theme(hwnd);
}

unsafe fn apply_theme(hwnd: Hwnd) {
    reset_edit_brush();
    let theme = wide(if is_dark() {
        "DarkMode_Explorer"
    } else {
        "Explorer"
    });
    for id in [ID_AGREEMENT, ID_PATH_EDIT] {
        let control = GetDlgItem(hwnd, id);
        if !control.is_null() {
            SetWindowTheme(control, theme.as_ptr(), std::ptr::null());
        }
    }
    set_dark_titlebar(hwnd);
    InvalidateRect(hwnd, std::ptr::null(), 0);
    for id in [
        ID_CHECK,
        ID_INSTALL,
        ID_CANCEL,
        ID_BROWSE,
        ID_LANG_RU,
        ID_LANG_EN,
        ID_THEME_DARK,
        ID_THEME_LIGHT,
    ] {
        InvalidateRect(GetDlgItem(hwnd, id), std::ptr::null(), 1);
    }
}

fn set_dark_titlebar(hwnd: Hwnd) {
    let value: i32 = if is_dark() { 1 } else { 0 };
    unsafe {
        if DwmSetWindowAttribute(hwnd, 20, &value, 4) != 0 {
            let _ = DwmSetWindowAttribute(hwnd, 19, &value, 4);
        }
    }
}

unsafe fn apply_language(hwnd: Hwnd) {
    let title = wide(&format!("ORVYN {VERSION} — {}", t().setup_suffix));
    SetWindowTextW(hwnd, title.as_ptr());

    let edit = GetDlgItem(hwnd, ID_AGREEMENT);
    if !edit.is_null() {
        let docs = format!(
            "{}\n\n{}\n\n{}",
            t().agreement,
            "-".repeat(72),
            t().policy
        );
        let text = wide(&docs.replace('\n', "\r\n"));
        SendMessageW(edit, WM_SETTEXT, 0, text.as_ptr() as isize);
    }
    let check = GetDlgItem(hwnd, ID_CHECK);
    if !check.is_null() {
        set_control_text(check, t().accept);
    }
    let dark = GetDlgItem(hwnd, ID_THEME_DARK);
    if !dark.is_null() {
        set_control_text(dark, t().theme_dark);
    }
    let light = GetDlgItem(hwnd, ID_THEME_LIGHT);
    if !light.is_null() {
        set_control_text(light, t().theme_light);
    }
    clear_error();
    InvalidateRect(hwnd, std::ptr::null(), 0);
    for id in [
        ID_CHECK,
        ID_INSTALL,
        ID_CANCEL,
        ID_BROWSE,
        ID_LANG_RU,
        ID_LANG_EN,
        ID_THEME_DARK,
        ID_THEME_LIGHT,
    ] {
        InvalidateRect(GetDlgItem(hwnd, id), std::ptr::null(), 1);
    }
}

unsafe extern "system" fn agreement_proc(
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    match message {
        WM_CREATE => {
            create_agreement_controls(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = std::mem::zeroed::<PaintStruct>();
            let dc = BeginPaint(hwnd, &mut ps);
            paint_client(hwnd, dc);
            EndPaint(hwnd, &ps);
            0
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let dc = wparam as Hdc;
            let c = colors();
            SetTextColor(dc, c.edit_text);
            SetBkColor(dc, c.edit_bg);
            edit_brush() as isize
        }
        WM_DRAWITEM => {
            let dis = &*(lparam as *const DrawItemStruct);
            let dpi = screen_dpi();
            match dis.ctl_id {
                id if id == ID_CHECK as u32 => draw_check(dis, dpi),
                id if id == ID_INSTALL as u32 => draw_button(dis, true, dpi, t().install),
                id if id == ID_CANCEL as u32 => draw_button(dis, false, dpi, t().cancel),
                id if id == ID_BROWSE as u32 => draw_button(dis, false, dpi, t().browse),
                id if id == ID_LANG_RU as u32 => draw_lang_button(dis, Lang::Ru, dpi),
                id if id == ID_LANG_EN as u32 => draw_lang_button(dis, Lang::En, dpi),
                id if id == ID_THEME_DARK as u32 => draw_theme_button(dis, true, dpi),
                id if id == ID_THEME_LIGHT as u32 => draw_theme_button(dis, false, dpi),
                _ => {}
            }
            1
        }
        WM_COMMAND => {
            match (wparam & 0xffff) as i32 {
                ID_INSTALL => {
                    if !CHECKED.load(Ordering::SeqCst) {
                        set_error(t().error_check);
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                        SetFocus(GetDlgItem(hwnd, ID_CHECK));
                        return 0;
                    }
                    let text = control_text(GetDlgItem(hwnd, ID_PATH_EDIT));
                    match validate_install_path(&text) {
                        Ok(path) => {
                            if let Ok(mut current) = INSTALL_PATH.lock() {
                                *current = path.display().to_string();
                            }
                            AGREED.store(true, Ordering::SeqCst);
                            DestroyWindow(hwnd);
                        }
                        Err(e) => {
                            set_error(&e);
                            InvalidateRect(hwnd, std::ptr::null(), 0);
                            SetFocus(GetDlgItem(hwnd, ID_PATH_EDIT));
                        }
                    }
                }
                ID_BROWSE => {
                    let text = control_text(GetDlgItem(hwnd, ID_PATH_EDIT));
                    if let Some(path) = browse_for_folder(hwnd, Path::new(&text)) {
                        set_control_text(GetDlgItem(hwnd, ID_PATH_EDIT), &path.display().to_string());
                        clear_error();
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                }
                ID_LANG_RU => {
                    set_lang(Lang::Ru);
                    apply_language(hwnd);
                }
                ID_LANG_EN => {
                    set_lang(Lang::En);
                    apply_language(hwnd);
                }
                ID_THEME_DARK => {
                    set_dark(true);
                    apply_theme(hwnd);
                }
                ID_THEME_LIGHT => {
                    set_dark(false);
                    apply_theme(hwnd);
                }
                ID_CANCEL => {
                    DestroyWindow(hwnd);
                }
                ID_CHECK => {
                    // BS_OWNERDRAW не переключает состояние сам — храним его явно.
                    let next = !CHECKED.load(Ordering::SeqCst);
                    CHECKED.store(next, Ordering::SeqCst);
                    clear_error();
                    InvalidateRect(hwnd, std::ptr::null(), 0);
                }
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

/// Показывает соглашение. Возвращает true, только если пользователь явно принял его.
fn show_agreement() -> bool {
    unsafe {
        SetProcessDPIAware();
        AGREED.store(false, Ordering::SeqCst);
        CHECKED.store(false, Ordering::SeqCst);
        clear_error();
        let dpi = screen_dpi();
        let s = |v: i32| v * dpi / 96;
        let screen_w = GetSystemMetrics(0);
        let screen_h = GetSystemMetrics(1);

        let client_w = s(720).min((screen_w - 40).max(s(560)));
        let client_h = s(660).min((screen_h - 80).max(s(520)));
        let style = WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
        let mut wr = Rect { left: 0, top: 0, right: client_w, bottom: client_h };
        AdjustWindowRect(&mut wr, style, 0);
        let win_w = wr.right - wr.left;
        let win_h = wr.bottom - wr.top;
        let x = ((screen_w - win_w) / 2).max(0);
        let y = ((screen_h - win_h) / 2).max(0);

        let instance = GetModuleHandleW(std::ptr::null());
        if instance.is_null() {
            msg(t().startup_failed);
            return false;
        }
        let class_name = wide("OrvynSetupAgreement");
        let class = WndClassW {
            style: 0,
            lpfn_wnd_proc: Some(agreement_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: instance,
            h_icon: {
                let icon = LoadIconW(instance, 1 as *const u16);
                if icon.is_null() {
                    LoadIconW(std::ptr::null_mut(), 32512 as *const u16)
                } else {
                    icon
                }
            },
            h_cursor: LoadCursorW(std::ptr::null_mut(), 32512 as *const u16),
            // Фон рисуем сами в WM_PAINT, стандартная кисть не нужна.
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
        };
        // Класс регистрируется один раз; ошибка «уже зарегистрирован» не мешает.
        let _ = RegisterClassW(&class);

        let title = wide(&format!("ORVYN {VERSION} — {}", t().setup_suffix));
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            style,
            x,
            y,
            win_w,
            win_h,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            msg(t().window_failed);
            return false;
        }
        // Современный вид заголовка и контролов на Windows 10/11.
        SetWindowTheme(hwnd, wide("Explorer").as_ptr(), std::ptr::null());
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        set_dark_titlebar(hwnd);
        SetFocus(GetDlgItem(hwnd, ID_CHECK));

        let mut message = std::mem::zeroed::<Msg>();
        while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(hwnd, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        AGREED.load(Ordering::SeqCst)
    }
}

fn default_install_dir() -> PathBuf {
    if let Some(saved) = reg_string(UNINSTALL_SUBKEY, "InstallLocation") {
        let path = PathBuf::from(expand_env_vars(saved.trim()));
        if is_safe_install_dir(&path) {
            return path;
        }
    }
    let base = env::var("LOCALAPPDATA").unwrap_or_else(|_| "C:\\".to_string());
    PathBuf::from(base).join("Programs").join(APP_NAME)
}

/// Папка для удаления: сначала папка самого Uninstall.exe, потом реестр.
///
/// Так переносимая копия удаляет себя, даже если в реестре остался старый путь.
fn uninstall_dir() -> PathBuf {
    if let Ok(exe) = env::current_exe() {
        if let Some(parent) = exe.parent() {
            if parent.join("ORVYN.exe").is_file() || parent.join("Uninstall.exe").is_file() {
                return parent.to_path_buf();
            }
        }
    }
    if let Some(saved) = reg_string(UNINSTALL_SUBKEY, "InstallLocation") {
        let path = PathBuf::from(expand_env_vars(saved.trim()));
        if is_safe_install_dir(&path) {
            return path;
        }
    }
    default_install_dir()
}

fn parse_dir_arg(args: &[String]) -> Option<PathBuf> {
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--dir" && i + 1 < args.len() {
            return Some(PathBuf::from(&args[i + 1]));
        }
        if let Some(rest) = args[i].strip_prefix("--dir=") {
            return Some(PathBuf::from(rest));
        }
        i += 1;
    }
    None
}

fn parse_lang_arg(args: &[String]) -> Option<Lang> {
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--lang" && i + 1 < args.len() {
            return match args[i + 1].to_ascii_lowercase().as_str() {
                "en" | "english" => Some(Lang::En),
                "ru" | "russian" => Some(Lang::Ru),
                _ => None,
            };
        }
        if let Some(rest) = args[i].strip_prefix("--lang=") {
            return match rest.to_ascii_lowercase().as_str() {
                "en" | "english" => Some(Lang::En),
                "ru" | "russian" => Some(Lang::Ru),
                _ => None,
            };
        }
        i += 1;
    }
    None
}

/// Тема интерфейса установщика и браузера: true — тёмная, false — светлая.
fn parse_theme_arg(args: &[String]) -> Option<bool> {
    let mut i = 1;
    while i < args.len() {
        let value = if args[i] == "--theme" && i + 1 < args.len() {
            Some(args[i + 1].to_ascii_lowercase())
        } else {
            args[i]
                .strip_prefix("--theme=")
                .map(|rest| rest.to_ascii_lowercase())
        };
        if let Some(value) = value {
            return match value.as_str() {
                "dark" => Some(true),
                "light" => Some(false),
                _ => None,
            };
        }
        i += 1;
    }
    None
}

/// Записывает выбранную тему в профиль браузера, только если профиль новый.
/// Существующие настройки не перезаписываются: выбор пользователя важнее.
fn apply_initial_theme() {
    let Ok(appdata) = env::var("APPDATA") else { return };
    let dir = PathBuf::from(appdata).join("Orvyn");
    if dir.join("store.json").exists() || dir.join("store.backup.json").exists() {
        return;
    }
    let theme = if is_dark() { "dark" } else { "light" };
    let json = format!("{{\"version\":3,\"settings\":{{\"theme\":\"{theme}\"}}}}");
    let path = dir.join("store.json");
    let tmp = dir.join("store.json.new");
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    if fs::write(&tmp, json.as_bytes()).is_ok() && fs::rename(&tmp, &path).is_ok() {
        return;
    }
    let _ = fs::remove_file(&tmp);
}

fn start_menu() -> Option<PathBuf> {
    env::var("APPDATA")
        .ok()
        .map(|p| PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs"))
}

fn desktop() -> Option<PathBuf> {
    env::var("USERPROFILE")
        .ok()
        .map(|p| PathBuf::from(p).join("Desktop"))
        .filter(|p| p.exists())
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a == "--uninstall") {
        uninstall();
        return;
    }

    let yes = args.iter().any(|a| a == "--yes");
    let no_launch = args.iter().any(|a| a == "--no-launch");
    if let Some(lang) = parse_lang_arg(&args) {
        set_lang(lang);
    }
    if let Some(dark) = parse_theme_arg(&args) {
        set_dark(dark);
    }
    let initial = parse_dir_arg(&args).unwrap_or_else(default_install_dir);
    if let Ok(mut path) = INSTALL_PATH.lock() {
        *path = initial.display().to_string();
    }

    if !yes && !show_agreement() {
        return;
    }

    let chosen = INSTALL_PATH
        .lock()
        .map(|p| p.clone())
        .unwrap_or_else(|_| initial.display().to_string());
    let target = match validate_install_path(&chosen) {
        Ok(path) => path,
        Err(e) => {
            msg(&format!("{}{e}", t().install_path_failed));
            return;
        }
    };

    if !webview_runtime_present() && !ensure_webview_runtime() {
        msg(t().webview_missing);
    }
    match install(&target) {
        Ok(exe) => {
            migrate_profile();
            if !no_launch {
                let _ = Command::new(&exe).spawn();
            }
        }
        Err(e) => msg(&format!("{}{e}", t().install_failed)),
    }
}

fn kill_image(name: &str) {
    let _ = Command::new("taskkill")
        .args(["/IM", name, "/T", "/F"])
        .silent()
        .status();
}

fn kill_browser() {
    kill_image("ORVYN.exe");
    // Windows отпускает файл не мгновенно; запись ниже всё равно повторяет попытки.
    std::thread::sleep(Duration::from_millis(400));
}

/// Удаляет папку сразу, а если файл занят — планирует удаление после выхода.
fn remove_dir_soon(dir: &Path) {
    let _ = fs::remove_dir_all(dir);
    if dir.exists() {
        schedule_remove_dir(dir);
    }
}

/// PowerShell переживает кириллицу и пробелы в пути лучше, чем cmd + rmdir.
fn schedule_remove_dir(dir: &Path) {
    let path = dir.display().to_string();
    let quoted = ps_quote(&path);
    // Uninstall.exe занят собственным процессом: после выхода папка может
    // освободиться не сразу, поэтому пробуем несколько раз.
    let script = format!(
        "Start-Sleep -Seconds 2; for ($i = 0; $i -lt 40; $i++) {{ \
         Remove-Item -LiteralPath {quoted} -Recurse -Force -ErrorAction SilentlyContinue; \
         if (-not (Test-Path -LiteralPath {quoted})) {{ break }}; \
         Start-Sleep -Milliseconds 500 }}",
        quoted = quoted
    );
    let ok = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &script,
        ])
        .silent()
        .spawn()
        .is_ok();
    if !ok {
        let script = format!("ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"", path);
        let _ = Command::new("cmd").args(["/c", &script]).silent().spawn();
    }
}

/// Удаляет всё содержимое папки, кроме запущенного Uninstall.exe.
fn remove_dir_contents_except_uninstaller(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_uninstaller = path.parent() == Some(dir)
            && path
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("Uninstall.exe"));
        if is_uninstaller {
            continue;
        }
        if path.is_dir() {
            let _ = fs::remove_dir_all(&path);
        } else {
            let _ = fs::remove_file(&path);
        }
    }
}

fn remove_shortcuts() {
    for name in [APP_NAME] {
        if let Some(sm) = start_menu() {
            let _ = fs::remove_file(sm.join(format!("{name}.lnk")));
        }
        if let Some(dt) = desktop() {
            let _ = fs::remove_file(dt.join(format!("{name}.lnk")));
        }
    }
}

fn paths_overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn current_exe_inside(dir: &Path) -> bool {
    env::current_exe()
        .ok()
        .map(|exe| exe.starts_with(dir))
        .unwrap_or(false)
}

/// Закрывает старые браузеры и убирает установки под прошлыми именами.
fn cleanup_legacy(target: &Path) {
    for old in LEGACY_NAMES {
        kill_image(&format!("{old}.exe"));
        if let Some(sm) = start_menu() {
            let _ = fs::remove_file(sm.join(format!("{old}.lnk")));
        }
        if let Some(dt) = desktop() {
            let _ = fs::remove_file(dt.join(format!("{old}.lnk")));
        }
        let _ = Command::new("reg")
            .args([
                "delete",
                &format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{old}"),
                "/f",
            ])
            .silent()
            .status();
        if let Ok(base) = env::var("LOCALAPPDATA") {
            let dir = PathBuf::from(base).join("Programs").join(old);
            if dir.exists() && !paths_overlap(&dir, target) && !current_exe_inside(&dir) {
                remove_dir_soon(&dir);
            }
        }
    }

    // Старая установка по умолчанию: при переезде в другую папку её нужно убрать.
    if let Ok(base) = env::var("LOCALAPPDATA") {
        let old_default = PathBuf::from(base).join("Programs").join(APP_NAME);
        if old_default.exists() && !paths_overlap(&old_default, target) && !current_exe_inside(&old_default) {
            remove_dir_soon(&old_default);
        }
    }
}

/// Переносит профиль ORBIT в папку ORVYN, чтобы не потерять настройки и пароли.
fn migrate_profile() {
    let Ok(appdata) = env::var("APPDATA") else { return };
    let old = PathBuf::from(&appdata).join("Orbit");
    let new = PathBuf::from(&appdata).join("Orvyn");
    if old.exists() && !new.exists() {
        let _ = fs::rename(&old, &new);
        // Если переименовать не удалось, браузер повторит перенос при первом запуске.
    }
}

/// Пишет файл, повторяя попытку: антивирус или прошлый процесс могут держать файл открытым.
fn write_retry(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut last = None;
    for _ in 0..40 {
        match fs::write(path, bytes) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = Some(e);
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
    Err(match last {
        Some(e) => format!("не могу записать {}: {e}", path.display()),
        None => format!("не могу записать {}", path.display()),
    })
}

/// Сначала пишет рядом, потом подменяет файл: при сбое старая версия остаётся целой.
fn write_atomic_retry(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("ORVYN");
    let tmp = path.with_file_name(format!("{name}.new"));
    let _ = fs::remove_file(&tmp);
    write_retry(&tmp, bytes)?;

    let mut last = None;
    for _ in 0..40 {
        match fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = Some(e);
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }

    // Антивирус может не отдать rename — пробуем прямую запись, но не теряем старый файл зря.
    let direct = write_retry(path, bytes);
    let _ = fs::remove_file(&tmp);
    match direct {
        Ok(()) => Ok(()),
        Err(e) => Err(match last {
            Some(rename) => format!("не могу заменить {}: {e} (rename: {rename})", path.display()),
            None => e,
        }),
    }
}

fn verify_payload(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let size = fs::metadata(path)
        .map_err(|e| format!("не могу проверить {}: {e}", path.display()))?
        .len();
    if size != bytes.len() as u64 {
        return Err(format!(
            "файл {} записан не полностью ({} из {} байт)",
            path.display(),
            size,
            bytes.len()
        ));
    }
    Ok(())
}

/// Копия установщика рядом с браузером: она умеет --uninstall и не зависит от Downloads.
fn install_uninstaller(dir: &Path) -> Result<PathBuf, String> {
    let src = env::current_exe().map_err(|e| format!("не могу найти установщик: {e}"))?;
    let dst = dir.join("Uninstall.exe");
    if same_file(&src, &dst) {
        return Ok(dst);
    }
    let _ = fs::remove_file(&dst);
    if fs::hard_link(&src, &dst).is_err() {
        fs::copy(&src, &dst).map_err(|e| format!("не могу создать Uninstall.exe: {e}"))?;
    }
    if !dst.is_file() {
        return Err("не удалось создать Uninstall.exe".to_string());
    }
    Ok(dst)
}

fn same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Убирает из папки установки только известный мусор прошлых сборок.
fn cleanup_install_dir(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if KEEP_FILES.iter().any(|k| k.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let obsolete = name == "browser.exe"
            || name.ends_with(".pdb")
            || name.ends_with(".old")
            || name.ends_with(".bak")
            || name.ends_with(".tmp")
            || name.ends_with(".new")
            || name.ends_with(".dmp")
            || name.ends_with(".log");
        if obsolete {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Есть ли на машине Microsoft Edge WebView2 Runtime.
///
/// ORVYN не тащит его с собой: Microsoft ставит Runtime вместе с Windows и Edge,
/// а на старых системах его нужно доустановить бесплатно.
fn webview_runtime_present() -> bool {
    let mut roots: Vec<PathBuf> = Vec::new();
    for key in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        if let Ok(v) = env::var(key) {
            roots.push(PathBuf::from(v).join("Microsoft").join("EdgeWebView").join("Application"));
        }
    }
    roots.iter().any(|root| {
        fs::read_dir(root)
            .map(|it| it.flatten().any(|e| e.path().join("EBWebView").is_dir()))
            .unwrap_or(false)
    })
}

/// Ставит WebView2 Runtime автоматически, если его нет. Используем официальный
/// Evergreen-буstrapper Microsoft: он ставит последнюю версию и обновляется сам.
/// Ничего не качаем, если Runtime уже присутствует.
fn ensure_webview_runtime() -> bool {
    if webview_runtime_present() {
        return true;
    }
    let dir = env::temp_dir().join("orvyn-webview2-runtime");
    if fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let bootstrap = dir.join("MicrosoftEdgeWebview2Setup.exe");
    let quoted = ps_quote(&bootstrap.to_string_lossy());
    let script = format!(
        "$ErrorActionPreference='Stop'; try {{ \
         Invoke-WebRequest -Uri 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' \
         -OutFile {quoted} -UseBasicParsing; \
         Start-Process -FilePath {quoted} -ArgumentList '/silent','/install' -Wait \
         }} catch {{ exit 1 }}",
        quoted = quoted
    );
    let ok = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &script,
        ])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let _ = fs::remove_file(&bootstrap);
    webview_runtime_present() || ok
}

fn install(target: &Path) -> Result<PathBuf, String> {
    if !is_safe_install_dir(target) {
        return Err("недопустимая папка установки".to_string());
    }
    fs::create_dir_all(target).map_err(|e| format!("не могу создать {}: {e}", target.display()))?;

    kill_browser();
    cleanup_legacy(target);

    let exe = target.join(format!("{APP_NAME}.exe"));
    write_atomic_retry(&exe, PAYLOAD)?;
    verify_payload(&exe, PAYLOAD)?;

    // Загрузчик WebView2 кладём рядом: без него Windows не запустит exe на чистой машине.
    let loader = target.join(LOADER_NAME);
    write_atomic_retry(&loader, LOADER_PAYLOAD)?;
    verify_payload(&loader, LOADER_PAYLOAD)?;

    let uninstaller = install_uninstaller(target)?;
    cleanup_install_dir(target);
    apply_initial_theme();

    if let Some(sm) = start_menu() {
        let _ = fs::create_dir_all(&sm);
        shortcut(&sm.join(format!("{APP_NAME}.lnk")), &exe);
    }
    if let Some(dt) = desktop() {
        shortcut(&dt.join(format!("{APP_NAME}.lnk")), &exe);
    }

    let dir_s = target.display().to_string();
    let exe_s = exe.display().to_string();
    let uninstall_s = uninstaller.display().to_string();
    let uninstall_cmd = format!("\"{uninstall_s}\" --uninstall");
    let size_kb = (fs::metadata(&exe).map(|m| m.len()).unwrap_or(0)
        + fs::metadata(&loader).map(|m| m.len()).unwrap_or(0)
        + fs::metadata(&uninstaller).map(|m| m.len()).unwrap_or(0))
        / 1024;

    let size_s = size_kb.to_string();
    let values: [(&str, &str, &str); 9] = [
        ("DisplayName", "REG_SZ", APP_NAME),
        ("DisplayVersion", "REG_SZ", VERSION),
        ("Publisher", "REG_SZ", APP_NAME),
        ("InstallLocation", "REG_SZ", &dir_s),
        ("DisplayIcon", "REG_SZ", &exe_s),
        ("UninstallString", "REG_SZ", &uninstall_cmd),
        ("EstimatedSize", "REG_DWORD", &size_s),
        ("NoModify", "REG_DWORD", "1"),
        ("NoRepair", "REG_DWORD", "1"),
    ];
    for (name, ty, data) in values {
        let _ = Command::new("reg")
            .args(["add", UNINSTALL_KEY, "/v", name, "/t", ty, "/d", data, "/f"])
            .silent()
            .status();
    }

    Ok(exe)
}

fn uninstall() {
    let args: Vec<String> = env::args().collect();
    let silent = args.iter().any(|a| a == "--yes");
    let dir = parse_dir_arg(&args).unwrap_or_else(uninstall_dir);

    if !is_safe_install_dir(&dir) {
        msg(t().uninstall_no_dir);
        return;
    }

    let has_files = dir.join("ORVYN.exe").is_file()
        || dir.join("Uninstall.exe").is_file()
        || dir.join(LOADER_NAME).is_file();
    if dir.exists() && !has_files {
        msg(&t().uninstall_not_found.replace("{}", &dir.display().to_string()));
        return;
    }

    // Windows не даёт удалить запущенный Uninstall.exe. Переносим его
    // в TEMP (или рядом с папкой, если TEMP на другом диске), чтобы
    // освободить папку установки.
    let moved = env::current_exe().ok().and_then(|current| {
        let inside = current
            .canonicalize()
            .ok()
            .zip(dir.canonicalize().ok())
            .is_some_and(|(exe, folder)| exe.starts_with(folder));
        if !inside {
            return None;
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let name = format!("orvyn-uninstall-{}-{stamp}.exe", std::process::id());
        for target in [env::temp_dir().join(&name), dir.with_file_name(&name)] {
            if fs::rename(&current, &target).is_ok() {
                return Some(target);
            }
        }
        None
    });

    // Собственный рабочий каталог тоже может держать папку.
    let _ = env::set_current_dir(env::temp_dir());
    kill_browser();
    remove_shortcuts();
    let _ = Command::new("reg")
        .args(["delete", UNINSTALL_KEY, "/f"])
        .silent()
        .status();

    // Даём процессам браузера время выйти и отпустить файлы.
    for _ in 0..20 {
        if !dir.exists() || fs::remove_dir_all(&dir).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    remove_dir_contents_except_uninstaller(&dir);
    if !silent {
        msg(t().uninstall_done);
    }
    if dir.exists() {
        schedule_remove_dir(&dir);
    }
    if let Some(moved) = moved {
        schedule_remove_dir(&moved);
    }
}

fn ps_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn shortcut(lnk: &Path, target: &Path) {
    let work = target.parent().map(|p| p.display().to_string()).unwrap_or_default();
    let script = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut({});$s.TargetPath={};$s.WorkingDirectory={};$s.IconLocation={};$s.Description='ORVYN — лёгкий браузер';$s.Save()",
        ps_quote(&lnk.display().to_string()),
        ps_quote(&target.display().to_string()),
        ps_quote(&work),
        ps_quote(&format!("{},0", target.display()))
    );
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .silent()
        .status();
}

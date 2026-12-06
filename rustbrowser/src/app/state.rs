//! Сборка состояния интерфейса: одно место, где Rust отдаёт данные в ui.html.
//!
//! Вынесено из app.rs для разгрузки основного файла.

use super::*;

impl App {
    /// Скрипты текущей страницы и их команды GM_registerMenuCommand.
    fn userscripts_site_json(&self, url: &str, tab_id: Option<usize>) -> Value {
        let mut scripts = crate::userscripts::site_scripts(url);
        let menus = tab_id.map(|id| self.gm_menu_commands(id)).unwrap_or_default();
        for item in &mut scripts {
            let sid = item["id"].as_str().unwrap_or("");
            let enabled = item["enabled"].as_bool().unwrap_or(false);
            // У выключенного скрипта команд быть не может: его код не работает.
            let list: Vec<Value> = if enabled {
                menus
                    .iter()
                    .filter(|(script, _, _)| script == sid)
                    .map(|(_, id, label)| json!({ "id": id, "label": label }))
                    .collect()
            } else {
                Vec::new()
            };
            item["menu"] = json!(list);
        }
        let count = scripts
            .iter()
            .filter(|s| s["enabled"].as_bool().unwrap_or(false))
            .count();
        json!({
            "url": url,
            "tabId": tab_id,
            "count": count,
            "total": scripts.len(),
            "scripts": scripts,
        })
    }

    pub(super) fn state(&self) -> Value {
        self.state_ex(true, true, true)
    }

    /// Собирает состояние для UI. Флаги позволяют не сериализовать неизменённые
    /// большие массивы в каждый refresh: JavaScript сохраняет предыдущие значения
    /// и обновляет их, когда приходят новые.
    fn state_ex(&self, with_history: bool, with_bookmarks: bool, with_downloads: bool) -> Value {
        // Обработчик контекстного меню вкладок читает этот флаг на UI-потоке.
        self.ff_ctx.store(
            self.store.settings.ui_style == "firefox",
            Ordering::Relaxed,
        );
        let vpn_status = self.vpn.status();
        let chrome_rows = self.chrome_rows();
        let tabs: Vec<Value> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                json!({
                    "id": t.id,
                    "title": t.title,
                    "url": t.url,
                    "active": i == self.active,
                    "loading": t.loading,
                    "pinned": t.pinned,
                    "incognito": t.incognito,
                    "muted": t.muted,
                    "sleeping": t.webview.is_none(),
                    "frozen": t.frozen,
                    "wid": t.webview.is_some(),
                    "msBlock": self.ms_block_reason(i),
                    "canDiscard": self.can_discard(i),
                    "favicon": t.favicon,
                    "scrollY": t.last_scroll.1.round() as i64,
                    "group": t.group,
                    "heap": (t.heap_mb * 10.0).round() / 10.0,
                    "private": (t.private_mb * 10.0).round() / 10.0,
                    "cpu": (t.cpu_pct * 10.0).round() / 10.0,
                    "pid": t.pid,
                    "idle": t.last_active.elapsed().as_secs() / 60,
                    "discardable": self.can_discard(i),
                    "split": t.split.as_ref().map(|sp| json!({
                        "url": sp.url,
                        "title": sp.title,
                        "loading": sp.loading,
                        "favicon": sp.favicon,
                        "flipped": t.split_flipped,
                        "ratio": t.split_ratio,
                    })),
                })
            })
            .collect();

        let mut history: Vec<&storage::HistoryEntry> =
            self.store.history.iter().rev().take(150).collect();
        history.reverse();

        let cur = self.current_tab();
        let cur_split = if self.active_pane == 1 {
            cur.and_then(|t| t.split.as_ref())
        } else {
            None
        };
        let dl: Vec<Value> = if with_downloads {
            self.downloads
                .iter()
                .map(|d| {
                    json!({
                        "id": d.id,
                        "name": d.name,
                        "url": d.url,
                        "path": d.path,
                        "bytes": d.bytes,
                        "total": d.total,
                        "speed": d.speed,
                        "state": d.state,
                        "reason": d.reason,
                        "created": d.created,
                        "finished": d.finished,
                        "exists": d.state == "completed" && !d.path.is_empty() && std::path::Path::new(&d.path).exists(),
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        let sleeping = self.tabs.iter().filter(|t| t.webview.is_none()).count();
        let dl_active = self
            .downloads
            .iter()
            .filter(|d| d.state == "progress" || d.state == "paused" || d.state == "blocked")
            .count();
        let closed_tabs: Vec<Value> = self
            .closed
            .iter()
            .rev()
            .take(12)
            .enumerate()
            .map(|(i, t)| {
                let idx = self.closed.len().saturating_sub(1 + i);
                json!({
                    "idx": idx,
                    "title": t.title,
                    "url": t.url,
                    "incognito": t.incognito,
                    "group": t.group,
                })
            })
            .collect();

        let cur_url = cur_split
            .map(|t| t.url.clone())
            .or_else(|| cur.map(|t| t.url.clone()))
            .unwrap_or_default();
        let cur_host = security::host_of(&cur_url).unwrap_or_default();
        let internal = cur_url.is_empty()
            || cur_url.starts_with("orvyn://")
            || cur_url.starts_with("rustbrowser://");
        let protected = self.store.protection_for(&cur_host);
        let perm_bits = self.store.perm_bits_for(&cur_host, self.perms.mask());
        let https = cur_url.starts_with("https://");
        let warning = security::suspicious_reason(&cur_url);
        let level = if internal {
            "idle"
        } else if warning.is_some() {
            "warn"
        } else if !protected {
            "off"
        } else if !https {
            "http"
        } else {
            "ok"
        };
        let sec_label = match level {
            "ok" => "Защита включена, соединение HTTPS",
            "http" => "Соединение без HTTPS",
            "off" => "Защита для этого сайта выключена",
            "warn" => "Адрес выглядит подозрительно",
            _ => "Внутренняя страница ORVYN",
        };
        let site_blocked = self.blocked_site.get(&cur_host).copied().unwrap_or(0);
        let mut top: Vec<(&String, &u32)> = self.blocked_domains.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let top_blocked: Vec<Value> = top
            .into_iter()
            .take(5)
            .map(|(h, n)| json!({ "host": h, "n": n }))
            .collect();
        let rules = adblock::snapshot();
        let idle_limit = self.ms_effective.1 as u64;
        let suggest_discard = self.store.settings.memory_saver
            && idle_limit > 0
            && self.tabs.iter().enumerate().any(|(i, t)| {
                self.can_discard(i)
                    && t.last_active.elapsed() >= Duration::from_secs(idle_limit * 60)
            });
        let spaces: Vec<Value> = self
            .store
            .workspaces
            .iter()
            .map(|w| {
                json!({
                    "id": w.id,
                    "name": w.name,
                    "icon": w.icon,
                    "count": w.tabs.len(),
                    "active": self.store.workspace_active == Some(w.id),
                })
            })
            .collect();

        let sets: Vec<Value> = self
            .store
            .saved_sets
            .iter()
            .map(|s| {
                json!({
                    "name": s.name,
                    "count": s.tabs.len(),
                    "created": s.created,
                    "titles": s.tabs.iter().take(4).map(|t| t.title.clone()).collect::<Vec<_>>(),
                })
            })
            .collect();

        // Рекомендация режима: по объёму ОЗУ, числу вкладок и питанию.
        let total_gb = self.sys_mem.total_mb / 1024.0;
        let n_tabs = self.tabs.len();
        let (rec_mode, rec_why) = if total_gb > 0.0 && total_gb < 8.5 {
            (
                "max",
                format!("{:.0} ГБ ОЗУ и {n_tabs} вкладок: максимальная экономия освободит память раньше.", total_gb),
            )
        } else if self.energy_low() {
            (
                "max",
                "Низкий заряд батареи: агрессивный режим продлит работу.".to_string(),
            )
        } else if n_tabs >= 40 {
            (
                "balanced",
                format!("{n_tabs} вкладок: сбалансированный режим освободит память без задержек."),
            )
        } else {
            (
                "balanced",
                format!("{:.0} ГБ ОЗУ и {n_tabs} вкладок: сбалансированный режим подходит лучше всего.", total_gb),
            )
        };
        let exc_mb: f64 = self
            .tabs
            .iter()
            .filter(|t| {
                let h = security::host_of(&t.url).unwrap_or_default();
                storage::site_list_matches(&self.store.settings.ms_exceptions, &h)
            })
            .map(|t| t.private_mb)
            .sum();
        let tip = !self.store.settings.ms_tip_dismissed
            && !self.store.settings.memory_saver
            && (n_tabs >= 12 || (self.sys_mem.free_pct > 0.0 && self.sys_mem.free_pct < 20.0));

        // Диспетчер задач: вкладки с памятью/ЦП и служебные процессы WebView2.
        let tasks: Vec<Value> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(i, t)| {
                json!({
                    "id": t.id,
                    "title": if t.title.is_empty() { t.url.clone() } else { t.title.clone() },
                    "url": t.url,
                    "pid": t.pid,
                    "mb": (t.private_mb * 10.0).round() / 10.0,
                    "cpu": (t.cpu_pct * 10.0).round() / 10.0,
                    "sleeping": t.webview.is_none(),
                    "frozen": t.frozen,
                    "block": self.ms_block_reason(i),
                    "canDiscard": self.can_discard(i),
                })
            })
            .collect();
        let tab_pids: Vec<u32> = self.tabs.iter().map(|t| t.pid).filter(|p| *p > 0).collect();
        let procs_list: Vec<Value> = self
            .webview_pids()
            .into_iter()
            .filter(|p| !tab_pids.contains(p))
            .map(|pid| {
                let (bytes, _) = monitor::process_usage(pid);
                json!({ "pid": pid, "mb": ((bytes as f64 / 1048576.0) * 10.0).round() / 10.0 })
            })
            .collect();

        let vault_origin = cur
            .and_then(|t| security::origin_of(&t.url))
            .map(|o| vault::canon_origin(&o))
            .unwrap_or_default();
        let revealed = self
            .vault_revealed
            .as_ref()
            .filter(|(_, _, at)| at.elapsed() < Duration::from_secs(30))
            .map(|(id, p, _)| (*id, p.clone()));
        let mut pw_counts: HashMap<String, usize> = HashMap::new();
        if let Some(v) = self.vault.as_ref() {
            for e in &v.entries {
                if !e.password.is_empty() {
                    *pw_counts.entry(e.password.clone()).or_insert(0) += 1;
                }
            }
        }
        let breach: HashMap<u64, u64> = self.vault_breach.iter().cloned().collect();
        let vault_entries: Vec<Value> = self
            .vault
            .as_ref()
            .map(|v| {
                v.entries
                    .iter()
                    .map(|e| {
                        let (score, reason) = vault::strength(&e.password);
                        let reused = pw_counts.get(&e.password).copied().unwrap_or(0) > 1;
                        json!({
                            "id": e.id,
                            "origin": e.origin,
                            "title": e.title,
                            "username": e.username,
                            "note": e.note,
                            "created": e.created,
                            "updated": e.updated,
                            "lastUsed": e.last_used,
                            "score": score,
                            "reason": reason,
                            "reused": reused,
                            "breached": breach.get(&e.id).copied().unwrap_or(0),
                            "password": revealed.as_ref().filter(|(id, _)| *id == e.id).map(|(_, p)| p.clone()),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let vault_prompt = self.vault_prompt.as_ref().map(|p| {
            json!({
                "kind": p.kind,
                "origin": p.origin,
                "username": p.username,
                "title": p.title,
            })
        });
        let vault_never = self.vault_never.clone();
        let vault_site_count = self.vault_site_count(&vault_origin);
        let vault_open = self.vault.is_some();

        let mut out = json!({
            "tabs": tabs,
            "pane": self.active_pane,
            "url": cur_split.map(|t| t.url.clone())
                .or_else(|| cur.map(|t| t.url.clone())).unwrap_or_default(),
            "title": cur_split.map(|t| t.title.clone())
                .or_else(|| cur.map(|t| t.title.clone())).unwrap_or_default(),
            "canBack": cur_split.map(|t| t.nav_pos > 0).unwrap_or_else(|| {
                cur.map(|t| {
                    t.webview.as_ref().and_then(|w| w.can_go_back().ok()).unwrap_or(false) || t.nav_pos > 0
                }).unwrap_or(false)
            }),
            "canForward": cur_split.map(|t| t.nav_pos + 1 < t.nav_history.len()).unwrap_or_else(|| {
                cur.map(|t| {
                    t.webview.as_ref().and_then(|w| w.can_go_forward().ok()).unwrap_or(false)
                        || t.nav_pos + 1 < t.nav_history.len()
                }).unwrap_or(false)
            }),
            "loading": cur_split.map(|t| t.loading)
                .or_else(|| cur.map(|t| t.loading)).unwrap_or(false),
            "bookmarked": cur_split.map(|t| self.is_bookmarked(&t.url))
                .or_else(|| cur.map(|t| self.is_bookmarked(&t.url))).unwrap_or(false),
            "incognito": cur.map(|t| t.incognito).unwrap_or(false),
            "muted": cur.map(|t| t.muted).unwrap_or(false),
            "blocked": self.blocked,
            "siteBlocked": site_blocked,
            "topBlocked": top_blocked,
            "security": {
                "level": level,
                "label": sec_label,
                "host": cur_host,
                "https": https,
                "protected": protected,
                "internal": internal,
                "warning": warning,
                "youtube": self.store.youtube_for(&cur_host),
                "youtubeHost": Self::is_youtube_host(&cur_host),
                "perms": {
                    "notif": perm_bits & 1 != 0,
                    "geo": perm_bits & 2 != 0,
                    "cam": perm_bits & 4 != 0,
                    "mic": perm_bits & 8 != 0,
                },
            },
            "protectionOn": self.store.settings.protection_on,
            "redirectGuard": self.store.settings.redirect_guard,
            "downloadGuard": self.store.settings.download_guard,
            "downloadStyle": self.store.settings.download_style,
            "allowMultiDownloads": self.store.settings.allow_multi_downloads,
            "mouseGestures": self.store.settings.mouse_gestures,
            "tabMetrics": self.store.settings.tab_metrics,
            "lazyTabs": self.store.settings.lazy_tabs,
            "youtubeBlockAds": self.store.settings.youtube_block_ads,
            "ytBlocked": self.yt_blocked,
            "adblockBusy": self.adblock_busy,
            "adblockReport": self.adblock_report,
            "adblockRules": {
                "version": rules.version,
                "updated": rules.updated,
                "auto": self.store.settings.adblock_rules_auto_update,
                "url": self.store.settings.adblock_rules_url,
                "lastCheck": adblock::last_check(),
                "lastError": if self.adblock_error.is_empty() {
                    adblock::last_error()
                } else {
                    self.adblock_error.clone()
                },
                "path": adblock::rules_path().to_string_lossy().to_string(),
                "hash": rules.sha256,
                "hosts": rules.blocked_hosts.len(),
                "cosmetic": rules.cosmetic.len(),
            },
            "lastFreed": (self.last_freed * 10.0).round() / 10.0,
            "suggestDiscard": suggest_discard,
            "cleanSize": self.clean_size,
            "cleanScanning": self.clean_scanning,
            "usage": self.usage.iter().map(|(h, n)| json!({ "host": h, "bytes": n })).collect::<Vec<_>>(),
            "usageScanning": self.usage_scanning,
            "lastClean": self.store.last_clean,
            "cleanHistory": self.store.settings.clean_history,
            "cleanCache": self.store.settings.clean_cache,
            "cleanCookies": self.store.settings.clean_cookies,
            "autoClean": self.store.settings.auto_clean,
            "autoCleanDays": self.store.settings.auto_clean_days,
            "qrUrl": self.qr.as_ref().map(|q| q.0.clone()).unwrap_or_default(),
            "qrSvg": self.qr.as_ref().map(|q| q.1.clone()).unwrap_or_default(),
            "closeWarn": self.store.settings.close_warn,
            "workspaces": spaces,
            "workspaceActive": self.store.workspace_active.unwrap_or(0),
            "sets": sets,
            "bkBookmarks": self.store.settings.backup_bookmarks,
            "bkSettings": self.store.settings.backup_settings,
            "bkHistory": self.store.settings.backup_history,
            "bkSession": self.store.settings.backup_session,
            "bkSpaces": self.store.settings.backup_spaces,
            "bkSets": self.store.settings.backup_sets,
            "bkReplace": self.store.settings.backup_replace,
            "accent": self.store.settings.accent,
            "accent2": self.store.settings.accent2,
            "tabShape": self.store.settings.tab_shape,
            "uiRadius": self.store.settings.ui_radius,
            "uiFont": self.store.settings.ui_font,
            "uiStyle": self.store.settings.ui_style,
            "bookmarksBar": self.store.settings.bookmarks_bar,
            "syncFolder": self.store.settings.sync_folder,
            "uiOpacity": self.store.settings.ui_opacity,
            "uiBlur": self.store.settings.ui_blur,
            "wallpaper": self.store.settings.wallpaper,
            "windowMode": self.store.settings.window_mode,
            "toolbarHidden": self.store.settings.toolbar_hidden,
            "panelLeft": self.store.settings.panel_left,
            "addressRow": self.store.settings.address_row,
            "warpAvailable": warp_cli_path().is_some(),
            "warpStatus": self.warp_status,
            "warpSince": self.warp_since.map(|t| t.elapsed().as_secs()).unwrap_or(0),
            "warpBusy": self.warp_busy,
            "warpError": self.warp_error,
            "warpAuto": self.store.settings.warp_auto,
            "vpnActive": self.vpn_proxy_port.is_some(),
            "vpnRoute": self.vpn_route,
            "vpnError": self.vpn_error,
            "vpnBusy": self.vpn_busy,
            "vpnPort": vpn_status.port,
            "vpnTorAvailable": self.vpn_tor_available,
            "vpnTorPath": self.store.settings.vpn_tor_path,
            "vpnProxyHost": self.store.settings.vpn_proxy_host,
            "vpnProxyPort": self.store.settings.vpn_proxy_port,
            "vpnCountry": self.vpn_country,
            "vpnPrivateTor": self.private_tor,
            "vpnConnections": vpn_status.active,
            "vpnBytesUp": vpn_status.bytes_up,
            "vpnBytesDown": vpn_status.bytes_down,
            "vpnUptime": self.vpn_started_at.map(|t| t.elapsed().as_secs()).unwrap_or(0),
            "translateLang": self.store.settings.translate_lang,
            "vaultExists": self.vault_exists,
            "recovery": self.recovery,
            "vaultError": self.vault_error,
            "vaultOrigin": vault_origin.clone(),
            "vaultMaster": self.vault.as_ref().map(|v| v.is_master()).unwrap_or_else(vault::has_master),
            "vaultOpen": vault_open,
            "vaultSiteCount": vault_site_count,
            "vault": self.vault.as_ref().map(|v| json!({
                "count": v.entries.len(),
                "entries": vault_entries,
                "siteCount": vault_site_count,
            })),
            "vaultPrompt": vault_prompt,
            "vaultUndo": !self.vault_undo.is_empty(),
            "vaultUndoCount": self.vault_undo.len(),
            "vaultNever": vault_never,
            "vaultBreachBusy": self.vault_breach_busy,
            "vaultBreachError": self.vault_breach_error,
            "passwordSaveOffer": self.store.settings.password_save_offer,
            "passwordAutofill": self.store.settings.password_autofill,
            "passwordGenerator": self.store.settings.password_generator,
            "passwordPrivateFill": self.store.settings.password_private_fill,
            "passwordAutolockMin": self.store.settings.password_autolock_min,
            "passwordBreachCheck": self.store.settings.password_breach_check,
            "passwordTipShown": self.store.settings.password_tip_shown,
            "passwordAutofillSingle": self.store.settings.password_autofill_single,
            "passwordSubdomains": self.store.settings.password_subdomains,
            "userscriptsEnabled": self.store.settings.userscripts_enabled,
            "userscriptsPrivate": self.store.settings.userscripts_private,
            "userscriptsCookies": self.store.settings.userscripts_cookies,
            "userscriptsCatalogSleazy": self.store.settings.userscripts_catalog_sleazy,
            "userscriptsUpdateMode": self.store.settings.userscripts_update_mode,
            "userscriptsMaxStorageMb": self.store.settings.userscripts_max_storage_mb,
            "userscriptsInstalled": crate::userscripts::with_registry(|r| r.scripts.len()),
            "userscriptsEnabledCount": crate::userscripts::enabled_count(),
            "userscriptsCatalog": crate::userscripts_catalog::meta_json(),
            // Скрипты, которые сработают на текущей странице: список, счётчик
            // включённых и зарегистрированные команды меню.
            "userscriptsSite": self.userscripts_site_json(
                &cur.map(|t| t.url.clone()).unwrap_or_default(),
                cur.map(|t| t.id),
            ),
            "importBrowsers": self.import_targets.iter().map(|b| json!({
                "id": b.id,
                "name": b.name,
                "profile": b.profile_name,
                "kind": match b.kind {
                    import::Kind::Chromium => "chromium",
                    import::Kind::Firefox => "firefox",
                },
                "bookmarks": b.bookmark_count,
                "history": b.history_count,
                "passwords": b.password_count,
                "locked": b.locked_passwords,
                "search": b.search_label,
                "note": b.password_note,
            })).collect::<Vec<_>>(),
            "aiOn": self.store.settings.ai_on,
            "aiSave": self.store.settings.ai_save,
            "aiBusy": self.ai_busy,
            "aiError": self.ai_error,
            "aiModel": self.ai_model,
            "aiEndpoint": self.store.settings.ai_endpoint,
            "aiKeySet": !self.store.settings.ai_key.trim().is_empty(),
            "aiModelCustom": self.store.settings.ai_model_custom,
            "aiMessages": self.ai_history.clone(),
            "aiContextChars": self.ai_context.as_ref().map(|s| s.chars().count()).unwrap_or(0),
            "startupMs": self.startup_ms,
            "appVersion": "1.3.2",
            "brand": crate::instance::BRAND,
            "updateChecking": self.update_checking,
            "updateText": self.update_result.as_ref().map(|r| match r {
                Ok(rel) => {
                    let title = if rel.name.trim().is_empty() { rel.tag.clone() } else { rel.name.clone() };
                    if update::is_newer(env!("CARGO_PKG_VERSION"), &rel.tag) {
                        format!("Доступна версия {} ({}) — {} МБ", rel.tag, title, rel.size_mb.max(1))
                    } else {
                        format!("Версия {} — последняя", rel.tag)
                    }
                }
                Err(e) => format!("Не удалось проверить: {e}"),
            }),
            "updateNotes": self.update_result.as_ref().map(|r| match r {
                Ok(rel) => rel.notes.clone(),
                Err(_) => String::new(),
            }).unwrap_or_default(),
            "updateReady": self
                .update_result
                .as_ref()
                .map(|r| matches!(r, Ok(rel) if update::is_newer(env!("CARGO_PKG_VERSION"), &rel.tag)))
                .unwrap_or(false),
            "themes": self.store.themes,
            "settingsSections": storage::SETTINGS_SECTIONS
                .iter()
                .map(|(id, name)| json!({ "id": id, "name": name }))
                .collect::<Vec<_>>(),
            "themePresets": storage::THEME_PRESETS
                .iter()
                .map(|(id, name)| json!({ "id": id, "name": name }))
                .collect::<Vec<_>>(),
            "themeJson": self.appearance_json(),
            "panel": self.panel,
            "profileId": self.profile_id,
            "guest": self.guest,
            "profileName": self.profiles_cache.iter()
                .find(|p| p.id == self.profile_id)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| storage::profile_display_name(&self.profile_id)),
            "collapsedGroups": self.collapsed_groups.iter().collect::<Vec<_>>(),
            "profiles": self.profiles_cache.iter().map(|p| json!({
                "id": p.id,
                "name": p.name,
                "color": p.color,
                "isDefault": p.is_default,
                "initial": p.name.chars().next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_else(|| "?".to_string()),
                "running": self.profiles_running.contains(&p.id),
            })).collect::<Vec<_>>(),
            "profileColor": self.profiles_cache.iter()
                .find(|p| p.id == self.profile_id)
                .map(|p| p.color.clone())
                .unwrap_or_else(|| storage::profile_color(&self.profile_id)),
            "profileInitial": self.profiles_cache.iter()
                .find(|p| p.id == self.profile_id)
                .and_then(|p| p.name.chars().next())
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| storage::profile_initial(&self.profile_id)),
            "maximized": self.maximized,
            "fullscreen": self.fullscreen,
            // Видео-фуллскрин: хром скрыт, украшения надо приглушать/паузить.
            "videoFullscreen": self.video_fullscreen_tab.is_some(),
            "chromeTop": self.chrome_bar_height(),
            // Единственный источник высот рядов — Rust. ui.html ставит эти
            // значения напрямую, поэтому CSS-константы больше не расходятся
            // с content_rect() (раньше полоса закладок была 34px в CSS и 32px
            // в Rust, а при пустом списке UI показывал её, а Rust — нет).
            "chromeTabbar": chrome_rows.0,
            "chromeToolbar": chrome_rows.1,
            "chromeBookmarks": chrome_rows.2,
            "windowMode": self.store.settings.window_mode,
            "zoom": cur.map(|t| t.zoom).unwrap_or(1.0),
            "theme": self.store.settings.theme,
            "snow": self.store.settings.snow,
            "particles": self.store.settings.particles || self.store.settings.snow,
            "particlesType": if self.store.settings.particles {
                self.store.settings.particles_type.clone()
            } else if self.store.settings.snow {
                "snow".to_string()
            } else {
                self.store.settings.particles_type.clone()
            },
            "particlesCount": self.store.settings.particles_count,
            "particlesColor": self.store.settings.particles_color,
            "particlesColorMode": self.store.settings.particles_color_mode,
            "particlesScale": self.store.settings.particles_scale,
            "particlesMixed": self.store.settings.particles_mixed,
            "particlesSpeed": self.store.settings.particles_speed,
            "particlesWind": self.store.settings.particles_wind,
            "particlesDir": self.store.settings.particles_dir,
            "particlesOpacity": self.store.settings.particles_opacity,
            "particlesTurbulence": self.store.settings.particles_turbulence,
            "particlesGravity": self.store.settings.particles_gravity,
            "particlesLayers": self.store.settings.particles_layers,
            "particlesGusts": self.store.settings.particles_gusts,
            "particlesFocusDim": self.store.settings.particles_focus_dim,
            "particlesPauseMinimized": self.store.settings.particles_pause_minimized,
            "particlesPauseBattery": self.store.settings.particles_pause_battery,
            // Зимний набор: активность считает storage::winter_active по
            // локальной дате; UI только рисует, ничего не решает сам.
            "winterActive": storage::winter_active(&self.store.settings),
            "winterAuto": self.store.settings.winter_auto,
            "winterOn": self.store.settings.winter_on,
            "winterStart": self.store.settings.winter_start,
            "winterEnd": self.store.settings.winter_end,
            // Снег на кромке окна убран из интерфейса: всегда выключен.
            // Поле в store оставляем для совместимости старых профилей.
            "decorSettle": false,
            "snowDrag": self.store.settings.snow_drag,
            "decorThickness": self.store.settings.decor_thickness,
            "decorMelt": self.store.settings.decor_melt,
            "plowOn": self.store.settings.plow_on,
            "plowInterval": self.store.settings.plow_interval,
            "plowSpeed": self.store.settings.plow_speed,
            "plowSize": self.store.settings.plow_size,
            "plowColor": self.store.settings.plow_color,
            "treeOn": self.store.settings.tree_on,
            "treeStyle": self.store.settings.tree_style,
            "treePos": self.store.settings.tree_pos,
            "treeSize": self.store.settings.tree_size,
            "treeToys": self.store.settings.tree_toys,
            "treeSnow": self.store.settings.tree_snow,
            "treeStar": self.store.settings.tree_star,
            "treeGifts": self.store.settings.tree_gifts,
            "treeWind": self.store.settings.tree_wind,
            "treeGarland": self.store.settings.tree_garland,
            "treeColors": self.store.settings.tree_colors,
            "countdownOn": self.store.settings.countdown_on,
            "frostOn": self.store.settings.frost_on,
            "fireworksOn": self.store.settings.fireworks_on,
            "ntpSettle": self.store.settings.ntp_settle,
            "ntpSearchRing": self.store.settings.ntp_search_ring,
            "glow": self.store.settings.glow,
            "anim": self.store.settings.anim,
            "proxyOn": self.store.settings.proxy_on,
            "proxyReady": self.store.settings.proxy_ready(),
            "proxyKind": self.store.settings.proxy_kind,
            "proxyHost": self.store.settings.proxy_host,
            "proxyPort": self.store.settings.proxy_port,
            "proxyStatus": self.proxy_status,
            "searchEngine": self.store.settings.engine(),
            "newtabSearchStyle": self.store.settings.newtab_search_style,
            "homepage": self.store.settings.homepage,
            "restoreSession": self.store.settings.restore_session,
            "memorySaver": self.store.settings.memory_saver,
            "memorySaverMode": self.ms_mode(),
            "freezeMinutes": self.ms_effective.0,
            "discardMinutes": self.ms_effective.1,
            "freezeSetting": self.store.settings.freeze_minutes,
            "discardSetting": self.store.settings.discard_minutes,
            "memoryPressure": self.store.settings.memory_pressure_pct,
            "maxActiveTabs": self.store.settings.max_active_tabs,
            "keepPinned": self.store.settings.keep_pinned,
            "energySaver": self.store.settings.energy_saver,
            "energyThreshold": self.store.settings.energy_threshold_pct,
            "energyLow": self.energy_low(),
            "msExceptions": self.store.settings.ms_exceptions,
            "msFast": self.store.settings.ms_fast,
            "msTipDismissed": self.store.settings.ms_tip_dismissed,
            "msHoverCards": self.store.settings.ms_hover_cards,
            "minimizeMode": self.store.settings.minimize_mode,
            "minimizeMinutes": self.store.settings.minimize_minutes,
            "minimizeKeepMedia": self.store.settings.minimize_keep_media,
            "minimizePlaceholder": self.store.settings.minimize_placeholder,
            "particlesPauseSettings": self.store.settings.particles_pause_settings,
            "particlesAutoOptimize": self.store.settings.particles_auto_optimize,
            "particlesNewyearColor": self.store.settings.particles_newyear_color,
            "particlesNewyearPages": self.store.settings.particles_newyear_pages,
            "particlesNewyearChrome": self.store.settings.particles_newyear_chrome,
            "minimized": self.minimized,
            "msTip": tip,
            "msAutoLevel": self.ms_auto_level,
            "msEvicted": self.store.settings.ms_evicted_total,
            "msFreed": self.store.settings.ms_freed_total_mb,
            "msExceptionsMb": (exc_mb * 10.0).round() / 10.0,
            "memTotalMb": (self.sys_mem.total_mb).round(),
            "memFreeMb": (self.sys_mem.free_mb).round(),
            "memFreePct": (self.sys_mem.free_pct * 10.0).round() / 10.0,
            "batteryPct": self.battery.map(|b| b.0),
            "batteryCharging": self.battery.map(|b| b.1).unwrap_or(true),
            "recMode": rec_mode,
            "recWhy": rec_why,
            "tabMenu": self.tab_menu,
            "idleMinutes": self.store.settings.idle_minutes,
            "ramLimit": self.store.settings.ram_limit_mb,
            "hwAccel": self.store.settings.hw_accel,
            "bgLimit": self.store.settings.bg_limit,
            "permNotifications": self.store.settings.perm_notifications,
            "permGeolocation": self.store.settings.perm_geolocation,
            "permCamera": self.store.settings.perm_camera,
            "permMicrophone": self.store.settings.perm_microphone,
            "status": self.status,
            "downloadBubble": self.download_bubble,
            "dlActive": dl_active,
            "closedCount": self.closed.len(),
            "closedTabs": closed_tabs,
            "sleeping": sleeping,
            "tasks": tasks,
            "processes": procs_list,
            "ram": (self.ram_mb * 10.0).round() / 10.0,
            "cpu": (self.cpu_pct * 10.0).round() / 10.0,
            "procs": self.procs,
        });
        if with_bookmarks {
            out["bookmarks"] = json!(self.store.bookmarks);
        }
        if with_history {
            out["history"] = json!(history);
        }
        if with_downloads {
            out["downloads"] = json!(dl);
        }
        out
    }

    pub(super) fn refresh(&mut self) {
        let pause = (self.store.settings.particles_pause_settings
            && self.panel.as_deref() == Some("settings"))
            || (self.store.settings.particles_pause_minimized && self.minimized)
            || (self.store.settings.particles_pause_battery
                && matches!(self.battery, Some((_, false))));
        if pause != self.particle_pause_active {
            self.particle_pause_active = pause;
            let js = format!(
                "window.__orvynPauseParticles && window.__orvynPauseParticles({})",
                if pause { "true" } else { "false" }
            );
            for t in self.tabs.iter() {
                if (t.url == "orvyn://newtab" || t.url.is_empty()) && t.webview.is_some() {
                    let _ = t.webview.as_ref().unwrap().evaluate_script(&js);
                }
            }
        }
        // Полноэкранное видео: украшения приглушаются, но не исчезают.
        let dim = self.store.settings.particles_focus_dim && self.video_fullscreen_tab.is_some();
        if dim != self.particle_dim_active {
            self.particle_dim_active = dim;
            let js = format!(
                "window.__orvynParticlesDim && window.__orvynParticlesDim({})",
                if dim { "true" } else { "false" }
            );
            for t in self.tabs.iter() {
                if (t.url == "orvyn://newtab" || t.url.is_empty()) && t.webview.is_some() {
                    let _ = t.webview.as_ref().unwrap().evaluate_script(&js);
                }
            }
        }
        let hs = history_sig(&self.store.history);
        let bs = bookmarks_sig(&self.store.bookmarks);
        let ds = downloads_sig(&self.downloads);
        let send_history = !self.lists_sent || hs != self.history_sig;
        let send_bookmarks = !self.lists_sent || bs != self.bookmarks_sig;
        let send_downloads = !self.lists_sent || ds != self.downloads_sig;
        let js = format!(
            "window.render && window.render({});",
            self.state_ex(send_history, send_bookmarks, send_downloads)
        );
        if self.chrome.evaluate_script(&js).is_ok() {
            self.history_sig = hs;
            self.bookmarks_sig = bs;
            self.downloads_sig = ds;
            self.lists_sent = true;
        }
    }

    /// Украшения хрома (снег на кромках, гирлянда, машина) рисуются в
    /// ui.html и читают настройки из обычного render-состояния. Поэтому им
    /// достаточно refresh: перезагружать страницы не нужно.
    pub(super) fn decor_changed(&mut self) {
        self.refresh();
    }

    /// Часть зимних настроек зашита в HTML новой вкладки (отсчёт, иней,
    /// салют, накопление на поиске). Их меняем перезагрузкой NTP.
    pub(super) fn decor_changed_ntp(&mut self) {
        self.reload_newtabs();
        self.refresh();
    }

    pub(super) fn reload_newtabs(&mut self) {
        self.newtab_cache = None;
        // После перезагрузки страниц флаг паузы нужно применить заново.
        self.particle_pause_active = false;
        // Сначала цвет подложки/WebView2, потом HTML: первый кадр уже в новой теме.
        self.refresh_webview_backgrounds();
        let html = self.newtab_html();
        for t in self.tabs.iter() {
            if t.url == "orvyn://newtab" || t.url.is_empty() {
                if let Some(wv) = t.webview.as_ref() {
                    let _ = wv.load_html(&html);
                }
            }
        }
    }
}

/// Подпись той части истории, которая реально уходит в UI (последние 150).
fn history_sig(items: &[storage::HistoryEntry]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for e in items.iter().rev().take(150) {
        e.url.hash(&mut h);
        e.title.hash(&mut h);
        e.ts.hash(&mut h);
    }
    h.finish()
}

fn bookmarks_sig(items: &[storage::Bookmark]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    items.len().hash(&mut h);
    for b in items {
        b.url.hash(&mut h);
        b.title.hash(&mut h);
    }
    h.finish()
}

fn downloads_sig(items: &[DownloadItem]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    items.len().hash(&mut h);
    for d in items {
        d.id.hash(&mut h);
        d.name.hash(&mut h);
        d.url.hash(&mut h);
        d.path.hash(&mut h);
        d.bytes.hash(&mut h);
        d.total.hash(&mut h);
        d.speed.hash(&mut h);
        d.state.hash(&mut h);
        d.reason.hash(&mut h);
        d.created.hash(&mut h);
        d.finished.hash(&mut h);
    }
    h.finish()
}

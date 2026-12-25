//! UI + wiring integrasi item 8,10–14 di halaman Pengaturan.
//! Semua tombol menjalankan protokol nyata di `integrations.rs`;
//! status menampilkan hasil/error asli, tidak ada tombol pajangan.

use crate::integrations as integ;
use crate::{draw_text, fid, migrate, store, text_w, update, wrap_lines,
            App, CastStarted, Msg, Pal, Page};
use eframe::egui;
use egui::{Color32, Pos2, Rect, Sense, Vec2};

impl App {
    pub(crate) fn current_pal(&self) -> Pal {
        match &self.custom_theme {
            Some(t) => {
                let c = |v: [u8; 3]| Color32::from_rgb(v[0], v[1], v[2]);
                Pal { bg: c(t.bg), panel: c(t.panel), card: c(t.card), card2: c(t.card2),
                      text: c(t.text), muted: c(t.muted), accent: c(t.accent), line: c(t.line), light: t.text[0] < 128 }
            }
            None => Pal::new(self.store.light, &self.store.accent),
        }
    }

    /// Pilihan tema bawaan/aksen manual mematikan tema JSON aktif.
    pub(crate) fn clear_custom_theme(&mut self) {
        if self.custom_theme.is_some() {
            self.custom_theme = None;
            self.store.theme_name.clear();
            self.theme_status = "Tema JSON dimatikan, memakai tema bawaan.".into();
        }
    }
    // ---------- hook pemutaran ----------
    pub(crate) fn integ_on_track_started(&mut self, t: &store::Track) {
        self.scrobble_id = t.id.clone();
        self.scrobble_started_at = integ::now_secs();
        self.scrobble_played = 0.0;
        self.scrobble_done = false;
        self.integ_playing_state = Some((t.id.clone(), true));
        self.discord_push(true);
        if self.store.lastfm_enabled && self.secrets.lastfm_ready() {
            let sec = self.secrets.clone();
            let (title, artist, dur) = (t.title.clone(), t.artist.clone(),
                                        self.dur_hint_for(t));
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                if let Err(e) = integ::lastfm_now_playing(&sec, &title, &artist, dur) {
                    let _ = tx.send(Msg::IntegStatus(format!("Last.fm: {}", e)));
                }
            });
        }
    }
    /// Dipanggil tiap frame dari update(): akumulasi dengar untuk scrobble
    /// + perubahan play/jeda untuk Discord.
    pub(crate) fn integ_tick(&mut self, playing: bool, dt: f64) {
        let Some(cur) = self.current.clone() else { return };
        if playing && self.scrobble_id == cur.id {
            self.scrobble_played += dt * self.store.speed as f64;
        }
        let state = (cur.id.clone(), playing);
        if self.integ_playing_state.as_ref() != Some(&state) && self.player_started {
            self.integ_playing_state = Some(state);
            self.discord_push(playing);
        }
        if self.store.lastfm_enabled && self.secrets.lastfm_ready()
            && !self.scrobble_done && self.scrobble_id == cur.id
            && integ::scrobble_eligible(self.dur_hint_for(&cur), self.scrobble_played) {
            self.scrobble_done = true;
            let sec = self.secrets.clone();
            let (title, artist, dur, started) =
                (cur.title.clone(), cur.artist.clone(),
                 self.dur_hint_for(&cur), self.scrobble_started_at);
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let msg = match integ::lastfm_scrobble(&sec, &title, &artist, started, dur) {
                    Ok(m) => m,
                    Err(e) => format!("Last.fm: {}", e),
                };
                let _ = tx.send(Msg::IntegStatus(msg));
            });
        }
    }
    pub(crate) fn start_discord(&mut self) {
        if let Some(c) = self.discord_client.take() { c.stop(); }
        match integ::DiscordClient::start(self.store.discord_client_id.clone()) {
            Ok(c) => {
                self.discord_client = Some(c);
                self.discord_push(self.player.snapshot().playing);
            }
            Err(e) => self.toast(e),
        }
    }
    fn discord_push(&self, playing: bool) {
        let Some(client) = &self.discord_client else { return };
        let now = integ::now_secs();
        let (title, artist, end) = match &self.current {
            Some(t) => {
                let dur = self.dur_hint_for(t);
                let pos = self.player.snapshot().pos;
                let end = if playing && dur > pos && dur > 0.0 {
                    now + (dur - pos) as u64
                } else { 0 };
                (t.title.clone(), t.artist.clone(), end)
            }
            None => ("AdiPlay".to_string(), "Siap memutar".to_string(), 0),
        };
        client.set_activity(integ::DiscordActivity {
            title, artist, playing,
            start_epoch: if playing { now } else { 0 },
            end_epoch: end,
            large_image: self.store.discord_large_image.clone(),
        });
    }

    // ---------- pesan async ----------
    pub(crate) fn integ_handle_msg(&mut self, msg: Msg) -> Option<Msg> {
        match msg {
            Msg::IntegStatus(s) => {
                self.lastfm_status = s.clone();
                self.cast_status = s.clone();
                self.toast(s);
                None
            }
            Msg::SyncPlain(res) => {
                match res {
                    Ok(text) => match migrate::import_backup(
                        &mut self.store, &text, migrate::ImportMode::Merge) {
                        Ok(rep) => {
                            self.store.save();
                            self.apply_player_settings();
                            self.sync_status = format!(
                                "Sinkron digabung: {} favorit, {} playlist ({} lagu), {} riwayat, {} tersimpan, {} statistik.",
                                rep.favorites, rep.playlists, rep.playlist_tracks,
                                rep.history, rep.saved, rep.stats);
                            self.toast("Sinkron selesai digabung");
                            self.fetch_home();
                        }
                        Err(e) => self.sync_status = format!("Impor sinkron gagal: {}", e),
                    },
                    Err(e) => { self.sync_status = e.clone(); self.toast(e); }
                }
                None
            }
            Msg::CastTargets(res) => {
                self.cast_busy = false;
                match res {
                    Ok(list) => {
                        self.cast_status = if list.is_empty() {
                            "Tidak ada perangkat DLNA/Chromecast menjawab di jaringan ini. Pastikan perangkat & AdiPlay satu Wi-Fi/LAN, lalu cari lagi.".into()
                        } else {
                            format!("{} perangkat menjawab discovery (DLNA/Chromecast).", list.len())
                        };
                        self.cast_targets = list;
                    }
                    Err(e) => self.cast_status = format!("Pencarian perangkat gagal: {}", e),
                }
                None
            }
            Msg::CastStarted(res) => {
                self.cast_busy = false;
                match res {
                    Ok(started) => {
                        if let Some(sess) = &started.session {
                            if !started.fingerprint_host.is_empty() {
                                self.store.cast_fingerprints.insert(
                                    started.fingerprint_host.clone(),
                                    sess.fingerprint.clone());
                                self.store.save();
                            }
                        }
                        self.cast_status = started.label.clone();
                        self.toast(started.label);
                        self.cast_session = started.session;
                        self.cast_dlna = started.dlna;
                        self.cast_server = Some(started.server);
                    }
                    Err(e) => { self.cast_status = e.clone(); self.toast(e); }
                }
                None
            }
            Msg::AuddHeard(res) => {
                self.audd_busy = false;
                match res {
                    Ok(Some(r)) => {
                        self.audd_status = format!("Terdengar: {} — {}{}",
                            r.artist, r.title,
                            if r.album.is_empty() { String::new() }
                            else { format!(" ({})", r.album) });
                        self.audd_result = Some(r);
                    }
                    Ok(None) => {
                        self.audd_status =
                            "AudD tidak mengenali suara itu. Coba lebih dekat/keras, bagian reff biasanya paling dikenali.".into();
                        self.audd_result = None;
                    }
                    Err(e) => { self.audd_status = e.clone(); self.toast(e); }
                }
                None
            }
            Msg::LastfmToken(res) => {
                match res {
                    Ok(token) => {
                        self.lastfm_token = token.clone();
                        let url = integ::lastfm_auth_url(
                            &self.secrets.lastfm_api_key, &token);
                        match update::open_url(&url) {
                            Ok(()) => self.lastfm_status =
                                "Halaman persetujuan Last.fm dibuka di browser. Setujui di sana, lalu kembali dan ketuk \"Selesai, ambil sesi\".".into(),
                            Err(e) => self.lastfm_status = format!(
                                "Buka manual {} lalu ketuk \"Selesai, ambil sesi\". ({})", url, e),
                        }
                    }
                    Err(e) => { self.lastfm_status = e.clone(); self.toast(e); }
                }
                None
            }
            Msg::LastfmSession(res) => {
                match res {
                    Ok((key, user)) => {
                        self.secrets.lastfm_session = key;
                        self.secrets.lastfm_user = user.clone();
                        match integ::save_secrets(&store::data_dir(), &self.secrets) {
                            Ok(()) => {
                                self.store.lastfm_enabled = true;
                                self.store.save();
                                self.lastfm_token.clear();
                                self.lastfm_status = format!(
                                    "Terhubung ke Last.fm sebagai {}. Scrobble aktif (lagu >30 dtk, diputar ≥ setengah/4 menit).", user);
                                self.toast("Last.fm terhubung");
                            }
                            Err(e) => self.lastfm_status =
                                format!("Sesi didapat tapi gagal disimpan ke vault: {}", e),
                        }
                    }
                    Err(e) => { self.lastfm_status = e.clone(); self.toast(e); }
                }
                None
            }
            other => Some(other),
        }
    }

    // ---------- helper UI ----------
    fn status_lines(&self, ui: &mut egui::Ui, text: &str, pal: &Pal) {
        if text.is_empty() { return; }
        let w = ui.available_width();
        let p = ui.painter().clone();
        let lines = wrap_lines(&p, text, fid(13.0, 600), w - 8.0);
        let shown = lines.len().min(5);
        let (r, _) = ui.allocate_exact_size(
            Vec2::new(w, shown as f32 * 19.0 + 4.0), Sense::hover());
        for (i, l) in lines.iter().take(shown).enumerate() {
            draw_text(&p, Pos2::new(r.left(), r.top() + i as f32 * 19.0), l,
                      fid(13.0, 600), pal.accent);
        }
    }
    fn note_lines(&self, ui: &mut egui::Ui, text: &str, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let lines = wrap_lines(&p, text, fid(12.5, 400), w - 8.0);
        let (r, _) = ui.allocate_exact_size(
            Vec2::new(w, lines.len() as f32 * 18.0 + 4.0), Sense::hover());
        for (i, l) in lines.iter().enumerate() {
            draw_text(&p, Pos2::new(r.left(), r.top() + i as f32 * 18.0), l,
                      fid(12.5, 400), pal.muted);
        }
    }
    /// Baris tombol pill yang membungkus; return id tombol yang diklik.
    fn btn_row(&mut self, ui: &mut egui::Ui, pal: &Pal,
               buttons: &[(&str, &str, bool)]) -> Option<String> {
        let w = ui.available_width();
        let p = ui.painter().clone();
        // hitung baris
        let mut rows: Vec<Vec<usize>> = vec![vec![]];
        let mut x = 0f32;
        for (i, (label, _, _)) in buttons.iter().enumerate() {
            let bw = text_w(&p, label, fid(13.5, 700)) + 32.0;
            if x > 0.0 && x + bw > w { rows.push(vec![]); x = 0.0; }
            rows.last_mut().unwrap().push(i);
            x += bw + 10.0;
        }
        let mut clicked = None;
        for row in rows {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::hover());
            let mut bx = r.left();
            for i in row {
                let (label, id, primary) = buttons[i];
                let bw = text_w(&p, label, fid(13.5, 700)) + 32.0;
                let br = Rect::from_min_size(Pos2::new(bx, r.top()), Vec2::new(bw, 44.0));
                let (fill, col) = if primary { (pal.accent, Color32::BLACK) }
                                  else { (pal.card2, pal.text) };
                if self.pill(ui, br, label, fill, col, fid(13.5, 700), id.to_string()) {
                    clicked = Some(id.to_string());
                }
                bx += bw + 10.0;
            }
        }
        clicked
    }
    fn secret_row(&mut self, ui: &mut egui::Ui, value: &mut String, hint: &str,
                  btn: &str, pal: &Pal, id: &str) -> bool {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::hover());
        crate::rrect(&p, Rect::from_min_max(row.min,
            Pos2::new(row.right() - 190.0, row.bottom())), 24.0, pal.card);
        let edit_rect = Rect::from_min_max(
            Pos2::new(row.left() + 18.0, row.top() + 8.0),
            Pos2::new(row.right() - 206.0, row.bottom() - 8.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect));
        let r = child.add(egui::TextEdit::singleline(value).hint_text(hint)
            .password(true).font(fid(14.0, 400)).text_color(pal.text).frame(false));
        if r.has_focus() { self.text_typing = true; }
        let br = Rect::from_min_size(Pos2::new(row.right() - 178.0, row.top()),
                                     Vec2::new(178.0, 48.0));
        self.pill(ui, br, btn, pal.accent, Color32::BLACK, fid(14.0, 800), id.to_string())
    }
    fn plain_input(&mut self, ui: &mut egui::Ui, value: &mut String,
                   hint: &str, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::hover());
        crate::rrect(&p, row, 24.0, pal.card);
        let edit_rect = Rect::from_min_max(
            Pos2::new(row.left() + 18.0, row.top() + 8.0),
            Pos2::new(row.right() - 18.0, row.bottom() - 8.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect));
        let r = child.add(egui::TextEdit::singleline(value).hint_text(hint)
            .font(fid(14.0, 400)).text_color(pal.text).frame(false));
        if r.has_focus() { self.text_typing = true; }
        ui.add_space(6.0);
    }

    // ---------- seksi Pengaturan ----------
    pub(crate) fn settings_integrations(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        self.settings_sync(ui, pal);
        self.settings_theme_json(ui, pal);
        self.settings_discord(ui, pal);
        self.settings_lastfm(ui, pal);
        self.settings_cast(ui, pal);
        self.settings_audd(ui, pal);
    }

    fn settings_sync(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        self.settings_section(ui, "Sinkron LAN & ekspor terenkripsi", pal);
        self.note_lines(ui,
            "Koleksi bisa dipindah antarperangkat tanpa akun: host LAN berkode pasangan (10 menit), file ekspor terenkripsi kata sandi, atau relay milikmu sendiri. Isi selalu terenkripsi (PBKDF2 + HMAC), relay/host tidak melihat isi polos. Rahasia Last.fm/AudD tidak ikut diekspor.", pal);
        let mut pw = self.sync_password.clone();
        let pw_clicked = self.secret_row(ui, &mut pw,
            "Kata sandi ekspor/relay (min. 6 karakter)", "Simpan kata sandi", pal, "sync-pw");
        if pw_clicked {
            self.sync_status = if pw.chars().count() >= 6 {
                "Kata sandi siap dipakai untuk ekspor/relay di bawah (tidak disimpan ke disk).".into()
            } else { "Kata sandi minimal 6 karakter.".into() };
        }
        self.sync_password = pw;
        ui.add_space(8.0);
        // ekspor/impor file terenkripsi (path sama dengan backup di atas)
        let mut backup_path = self.backup_path.clone();
        if self.input_row(ui, &mut backup_path, "Path file ekspor terenkripsi .json",
                          "Ekspor terenkripsi", pal, "sync-export") {
            let path = backup_path.trim().to_string();
            let plain = migrate::export_backup(&self.store);
            let password = self.sync_password.clone();
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let msg = integ::encrypt_export(&plain, &password)
                    .and_then(|blob| std::fs::write(&path, blob)
                        .map_err(|e| format!("Tulis file gagal: {}", e)))
                    .map(|_| format!("Ekspor terenkripsi tersimpan: {}", path))
                    .unwrap_or_else(|e| format!("Ekspor terenkripsi gagal: {}", e));
                let _ = tx.send(Msg::IntegStatus(msg));
            });
            self.sync_status = "Mengenkripsi ekspor…".into();
        }
        self.backup_path = backup_path;
        ui.add_space(8.0);
        let mut import_path = self.import_path.clone();
        if self.input_row(ui, &mut import_path, "Path file ekspor terenkripsi untuk diimpor",
                          "Impor terenkripsi", pal, "sync-import") {
            let path = import_path.trim().to_string();
            let password = self.sync_password.clone();
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let res = std::fs::read_to_string(&path)
                    .map_err(|e| format!("Tidak bisa membaca file: {}", e))
                    .and_then(|text| integ::decrypt_export(&text, &password));
                let _ = tx.send(Msg::SyncPlain(res));
            });
            self.sync_status = "Mendekripsi impor…".into();
        }
        self.import_path = import_path;
        ui.add_space(10.0);
        // host LAN
        match &self.sync_host {
            Some(host) if !host.is_expired() => {
                let remain = host.expires_at.saturating_sub(integ::now_secs());
                self.status_lines(ui, &format!(
                    "Host LAN aktif: alamat {} • kode pasangan {} • sisa {}:{:02} • sudah diambil {}×. Di perangkat lain isi alamat + kode itu lalu ketuk Ambil dari LAN.",
                    host.addr, host.code, remain / 60, remain % 60,
                    *host.served.lock().unwrap()), pal);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                if let Some(id) = self.btn_row(ui, pal,
                    &[("Hentikan host LAN", "sync-host-stop", false)]) {
                    if id == "sync-host-stop" {
                        if let Some(h) = self.sync_host.take() { h.stop(); }
                        self.sync_status = "Host LAN dihentikan.".into();
                    }
                }
            }
            _ => {
                if self.sync_host.is_some() {
                    self.sync_host = None;
                    self.sync_status = "Host LAN kedaluwarsa (10 menit). Buat kode baru bila perlu.".into();
                }
                if let Some(id) = self.btn_row(ui, pal,
                    &[("Buat kode pasangan & host LAN", "sync-host-start", true)]) {
                    if id == "sync-host-start" {
                        match integ::generate_pairing_code().and_then(|code| {
                            let plain = migrate::export_backup(&self.store);
                            let payload = integ::encrypt_export(&plain,
                                &integ::normalize_pairing_code(&code))?;
                            integ::start_sync_host(payload, code)
                        }) {
                            Ok(host) => {
                                self.sync_status = format!(
                                    "Host LAN aktif di {} dengan kode {} (10 menit).",
                                    host.addr, host.code);
                                self.sync_host = Some(host);
                            }
                            Err(e) => { self.sync_status = e.clone(); self.toast(e); }
                        }
                    }
                }
            }
        }
        // klien LAN
        let mut addr = self.sync_addr_input.clone();
        self.plain_input(ui, &mut addr, "Alamat host LAN, contoh 192.168.1.5:38476", pal);
        self.sync_addr_input = addr;
        let mut code = self.sync_code_input.clone();
        if self.input_row(ui, &mut code, "Kode pasangan dari host, contoh AB3D-EF7H",
                          "Ambil dari LAN", pal, "sync-fetch") {
            let (a, c) = (self.sync_addr_input.clone(), code.clone());
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::SyncPlain(integ::fetch_lan_sync(&a, &c)));
            });
            self.sync_status = "Mengambil dari host LAN…".into();
        }
        self.sync_code_input = code;
        ui.add_space(10.0);
        // relay opsional
        let mut relay = self.relay_input.clone();
        self.plain_input(ui, &mut relay,
            "URL relay milikmu (opsional), contoh https://relay.kamu.id/adiplay", pal);
        self.relay_input = relay;
        if let Some(id) = self.btn_row(ui, pal, &[
            ("Unggah terenkripsi ke relay", "relay-put", false),
            ("Ambil dari relay & gabung", "relay-get", false),
        ]) {
            self.store.relay_url = self.relay_input.trim().to_string();
            self.store.save();
            let url = self.relay_input.clone();
            let password = self.sync_password.clone();
            let tx = self.tx.clone();
            if id == "relay-put" {
                let plain = migrate::export_backup(&self.store);
                std::thread::spawn(move || {
                    let msg = integ::encrypt_export(&plain, &password)
                        .and_then(|blob| integ::relay_put(&url, &blob))
                        .unwrap_or_else(|e| format!("Relay gagal: {}", e));
                    let _ = tx.send(Msg::IntegStatus(msg));
                });
                self.sync_status = "Mengenkripsi & mengunggah ke relay…".into();
            } else {
                std::thread::spawn(move || {
                    let _ = tx.send(Msg::SyncPlain(integ::relay_get(&url, &password)));
                });
                self.sync_status = "Mengambil dari relay…".into();
            }
        }
        self.status_lines(ui, &self.sync_status.clone(), pal);
    }

    pub(crate) fn settings_theme_json(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        self.settings_section(ui, "Tema JSON (deklaratif)", pal);
        self.note_lines(ui, &format!(
            "Tema hanya data warna di folder {} — tidak ada kode yang dijalankan. Warna tidak valid ditolak dengan pesan, tema lama tetap dipakai.",
            integ::themes_dir(&store::data_dir()).to_string_lossy()), pal);
        let mut buttons: Vec<(String, String, bool)> = vec![
            ("Bawaan".into(), "theme-default".into(), self.custom_theme.is_none())];
        for t in &self.themes {
            buttons.push((t.name.clone(), format!("theme-{}", t.name),
                          self.store.theme_name == t.name));
        }
        let refs: Vec<(&str, &str, bool)> = buttons.iter()
            .map(|(a, b, c)| (a.as_str(), b.as_str(), *c)).collect();
        if let Some(id) = self.btn_row(ui, pal, &refs) {
            if id == "theme-default" {
                self.custom_theme = None;
                self.store.theme_name.clear();
                self.store.save();
                self.theme_status = "Tema bawaan dipakai.".into();
            } else if let Some(name) = id.strip_prefix("theme-") {
                if let Some(t) = self.themes.iter().find(|t| t.name == name).cloned() {
                    self.theme_status = if t.warnings.is_empty() {
                        format!("Tema '{}' dipakai.", t.name)
                    } else {
                        format!("Tema '{}' dipakai. Peringatan: {}", t.name, t.warnings.join(" "))
                    };
                    self.store.theme_name = t.name.clone();
                    self.store.light = t.light;
                    self.store.save();
                    self.custom_theme = Some(t);
                }
            }
        }
        if let Some(id) = self.btn_row(ui, pal, &[
            ("Buat file tema contoh", "theme-example", false),
            ("Muat ulang folder tema", "theme-reload", false),
        ]) {
            if id == "theme-example" {
                match integ::write_example_theme(&store::data_dir()) {
                    Ok(p) => {
                        let (themes, errors) = integ::list_themes(&store::data_dir());
                        self.themes = themes; self.theme_errors = errors;
                        self.theme_status = format!(
                            "Contoh tema ditulis ke {}. Sunting warnanya, lalu Muat ulang.", p.to_string_lossy());
                    }
                    Err(e) => self.theme_status = format!("Gagal menulis contoh tema: {}", e),
                }
            } else {
                let (themes, errors) = integ::list_themes(&store::data_dir());
                self.theme_status = format!("{} tema valid dimuat.", themes.len());
                self.themes = themes; self.theme_errors = errors;
                if !self.store.theme_name.is_empty() {
                    self.custom_theme = self.themes.iter()
                        .find(|t| t.name == self.store.theme_name).cloned();
                    if self.custom_theme.is_none() {
                        self.theme_status = format!(
                            "Tema aktif '{}' tidak ada lagi, memakai bawaan.", self.store.theme_name);
                    }
                }
            }
        }
        for e in self.theme_errors.clone() {
            self.note_lines(ui, &format!("Ditolak: {}", e), pal);
        }
        self.status_lines(ui, &self.theme_status.clone(), pal);
    }

    pub(crate) fn settings_discord(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        self.settings_section(ui, "Discord Rich Presence", pal);
        self.note_lines(ui,
            "Memakai Client ID aplikasi Discord MILIKMU (Discord Developer Portal > New Application > General Information). AdiPlay tidak membawa ID bawaan. Discord desktop harus terbuka.", pal);
        let mut input = self.discord_input.clone();
        self.plain_input(ui, &mut input, "Client ID Discord kamu (17–20 digit)", pal);
        self.discord_input = input;
        let mut img = self.discord_image_input.clone();
        self.plain_input(ui, &mut img,
            "Kunci aset gambar besar (opsional, dari Rich Presence > Art Assets)", pal);
        self.discord_image_input = img;
        if let Some(v) = self.toggle_row(ui, "Rich Presence Discord",
            "Tampilkan lagu yang diputar di profil Discord",
            self.store.discord_enabled, "NYALA", "MATI", pal, "set-discord") {
            if v {
                match integ::validate_discord_client_id(&self.discord_input) {
                    Ok(id) => {
                        self.store.discord_client_id = id;
                        self.store.discord_large_image =
                            self.discord_image_input.trim().to_string();
                        self.store.discord_enabled = true;
                        self.store.save();
                        self.start_discord();
                    }
                    Err(e) => self.toast(e),
                }
            } else {
                self.store.discord_enabled = false;
                self.store.save();
                if let Some(c) = self.discord_client.take() { c.stop(); }
                self.toast("Discord Rich Presence dimatikan");
            }
        }
        if self.store.discord_enabled {
            if let Some(id) = self.btn_row(ui, pal,
                &[("Simpan & sambung ulang Discord", "discord-reconnect", false)]) {
                if id == "discord-reconnect" {
                    match integ::validate_discord_client_id(&self.discord_input) {
                        Ok(cid) => {
                            self.store.discord_client_id = cid;
                            self.store.discord_large_image =
                                self.discord_image_input.trim().to_string();
                            self.store.save();
                            self.start_discord();
                        }
                        Err(e) => self.toast(e),
                    }
                }
            }
            let status = self.discord_client.as_ref()
                .map(|c| c.status()).unwrap_or_else(|| "Belum terhubung".into());
            self.status_lines(ui, &status, pal);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(800));
        }
    }

    pub(crate) fn settings_lastfm(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        self.settings_section(ui, "Last.fm (scrobble)", pal);
        self.note_lines(ui, &format!(
            "Memakai API key + shared secret MILIKMU (last.fm/api/account/create). Kata sandi Last.fm tidak pernah diminta; sesi disimpan di vault: {}.",
            integ::vault_protection_label()), pal);
        let mut key = self.lastfm_key_input.clone();
        let key_hint = if self.secrets.lastfm_api_key.is_empty() {
            "API key Last.fm kamu".to_string()
        } else { "API key tersimpan (kosongkan bila tidak diganti)".to_string() };
        self.plain_input(ui, &mut key, &key_hint, pal);
        self.lastfm_key_input = key;
        let mut secret = self.lastfm_secret_input.clone();
        let sec_hint = if self.secrets.lastfm_secret.is_empty() {
            "Shared secret Last.fm kamu".to_string()
        } else { "Shared secret tersimpan (kosongkan bila tidak diganti)".to_string() };
        let save_clicked = self.secret_row(ui, &mut secret, &sec_hint,
                                           "Simpan key & secret", pal, "lastfm-save");
        self.lastfm_secret_input = secret;
        if save_clicked {
            if !self.lastfm_key_input.trim().is_empty() {
                self.secrets.lastfm_api_key = self.lastfm_key_input.trim().to_string();
            }
            if !self.lastfm_secret_input.trim().is_empty() {
                self.secrets.lastfm_secret = self.lastfm_secret_input.trim().to_string();
            }
            self.lastfm_key_input.clear();
            self.lastfm_secret_input.clear();
            match integ::save_secrets(&store::data_dir(), &self.secrets) {
                Ok(()) => self.lastfm_status =
                    "API key & shared secret tersimpan di vault. Ketuk Hubungkan Last.fm.".into(),
                Err(e) => self.lastfm_status = format!("Simpan vault gagal: {}", e),
            }
        }
        ui.add_space(8.0);
        let mut buttons: Vec<(&str, &str, bool)> = vec![
            ("Hubungkan Last.fm", "lastfm-connect", !self.secrets.lastfm_ready())];
        if !self.lastfm_token.is_empty() {
            buttons.push(("Selesai, ambil sesi", "lastfm-session", true));
        }
        if self.secrets.lastfm_ready() {
            buttons.push(("Putuskan Last.fm", "lastfm-disconnect", false));
        }
        buttons.push(("Hapus semua rahasia vault", "vault-clear", false));
        if let Some(id) = self.btn_row(ui, pal, &buttons) {
            match id.as_str() {
                "lastfm-connect" => {
                    if self.secrets.lastfm_api_key.is_empty()
                        || self.secrets.lastfm_secret.is_empty() {
                        self.lastfm_status =
                            "Simpan API key & shared secret dulu.".into();
                    } else {
                        let key = self.secrets.lastfm_api_key.clone();
                        let tx = self.tx.clone();
                        std::thread::spawn(move || {
                            let _ = tx.send(Msg::LastfmToken(
                                integ::lastfm_get_token(&key)));
                        });
                        self.lastfm_status = "Meminta token ke Last.fm…".into();
                    }
                }
                "lastfm-session" => {
                    let (k, s, t) = (self.secrets.lastfm_api_key.clone(),
                                      self.secrets.lastfm_secret.clone(),
                                      self.lastfm_token.clone());
                    let tx = self.tx.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(Msg::LastfmSession(
                            integ::lastfm_get_session(&k, &s, &t)));
                    });
                    self.lastfm_status = "Mengambil sesi Last.fm…".into();
                }
                "lastfm-disconnect" => {
                    self.secrets.lastfm_session.clear();
                    self.secrets.lastfm_user.clear();
                    self.store.lastfm_enabled = false;
                    self.store.save();
                    match integ::save_secrets(&store::data_dir(), &self.secrets) {
                        Ok(()) => self.lastfm_status =
                            "Last.fm diputuskan; sesi dihapus dari vault (key & secret tetap tersimpan).".into(),
                        Err(e) => self.lastfm_status = format!("Hapus sesi gagal: {}", e),
                    }
                }
                "vault-clear" => {
                    self.secrets = integ::Secrets::default();
                    self.store.lastfm_enabled = false;
                    self.store.save();
                    match integ::clear_secrets(&store::data_dir()) {
                        Ok(()) => self.lastfm_status =
                            "Semua rahasia vault dihapus (Last.fm & AudD).".into(),
                        Err(e) => self.lastfm_status = format!("Hapus vault gagal: {}", e),
                    }
                }
                _ => {}
            }
        }
        if let Some(v) = self.toggle_row(ui, "Scrobble ke Last.fm",
            "Now playing + scrobble lagu yang memenuhi aturan Last.fm",
            self.store.lastfm_enabled, "NYALA", "MATI", pal, "set-lastfm") {
            if v && !self.secrets.lastfm_ready() {
                self.lastfm_status = "Hubungkan Last.fm dulu sebelum menyalakan scrobble.".into();
            } else {
                self.store.lastfm_enabled = v;
                self.store.save();
            }
        }
        self.status_lines(ui, &self.lastfm_status.clone(), pal);
    }

    pub(crate) fn settings_cast(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        self.settings_section(ui, "DLNA & Chromecast", pal);
        self.note_lines(ui,
            "Hanya perangkat yang benar-benar menjawab discovery di jaringan ini yang ditampilkan (SSDP untuk DLNA, mDNS untuk Chromecast). Lagu disajikan lewat URL LAN bertoken selama cast aktif. Status berasal dari jawaban perangkat, bukan janji bunyi.", pal);
        let active = self.cast_session.is_some() || self.cast_dlna.is_some();
        let mut buttons: Vec<(&str, &str, bool)> = vec![
            (if self.cast_busy { "Mencari…" } else { "Cari perangkat" },
             "cast-discover", !active)];
        if active {
            buttons.push(("Jeda cast", "cast-pause", false));
            buttons.push(("Lanjut cast", "cast-resume", false));
            buttons.push(("Hentikan cast", "cast-stop", true));
        }
        if !self.store.cast_fingerprints.is_empty() {
            buttons.push(("Hapus catatan sidik jari Chromecast", "cast-forget-fp", false));
        }
        if let Some(id) = self.btn_row(ui, pal, &buttons) {
            match id.as_str() {
                "cast-discover" if !self.cast_busy => {
                    self.cast_busy = true;
                    self.cast_status = "Mencari perangkat DLNA & Chromecast di LAN…".into();
                    let tx = self.tx.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(Msg::CastTargets(
                            integ::discover_cast_targets(
                                std::time::Duration::from_secs(4))));
                    });
                }
                "cast-pause" => {
                    if let Some(s) = &self.cast_session { s.pause(); }
                    if let Some(r) = self.cast_dlna.clone() {
                        let tx = self.tx.clone();
                        std::thread::spawn(move || {
                            let m = integ::dlna_pause(&r)
                                .unwrap_or_else(|e| e);
                            let _ = tx.send(Msg::IntegStatus(m));
                        });
                    }
                }
                "cast-resume" => {
                    if let Some(s) = &self.cast_session { s.resume(); }
                    if let Some(r) = self.cast_dlna.clone() {
                        let tx = self.tx.clone();
                        std::thread::spawn(move || {
                            let m = integ::dlna_resume(&r)
                                .unwrap_or_else(|e| e);
                            let _ = tx.send(Msg::IntegStatus(m));
                        });
                    }
                }
                "cast-stop" => self.cast_stop_all(),
                "cast-forget-fp" => {
                    self.store.cast_fingerprints.clear();
                    self.store.save();
                    self.cast_status =
                        "Catatan sidik jari Chromecast dihapus; koneksi berikutnya dicatat ulang (TOFU).".into();
                }
                _ => {}
            }
        }
        if active {
            if let Some(s) = &self.cast_session {
                self.status_lines(ui, &s.status(), pal);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(800));
            }
        }
        // daftar perangkat
        let targets = self.cast_targets.clone();
        for (i, target) in targets.iter().enumerate() {
            let label = format!("Putar di {} ({})", target.name(), target.kind_label());
            let id = format!("cast-play-{}", i);
            if let Some(clicked) = self.btn_row(ui, pal, &[(&label, &id, false)]) {
                if clicked == id { self.cast_start(target.clone()); }
            }
        }
        self.status_lines(ui, &self.cast_status.clone(), pal);
    }
    fn cast_stop_all(&mut self) {
        if let Some(s) = self.cast_session.take() { s.stop(); }
        if let Some(r) = self.cast_dlna.take() {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let m = integ::dlna_stop(&r).unwrap_or_else(|e| e);
                let _ = tx.send(Msg::IntegStatus(m));
            });
        }
        if let Some(srv) = self.cast_server.take() { srv.stop(); }
        self.cast_status = "Cast dihentikan, URL stream LAN ditutup.".into();
    }
    fn cast_start(&mut self, target: integ::CastTarget) {
        let Some(cur) = self.current.clone() else {
            self.cast_status = "Putar/pilih lagu dulu, lalu cast lagu itu.".into();
            self.toast("Pilih lagu dulu untuk cast");
            return;
        };
        if self.cast_busy { return; }
        self.cast_stop_all();
        self.cast_busy = true;
        self.cast_status = format!("Menghubungi {} ({})…",
                                   target.name(), target.kind_label());
        let port = self.port;
        let low = self.effective_low();
        let expected_fp = match &target {
            integ::CastTarget::Chromecast(d) => self.store.cast_fingerprints
                .get(&d.host).cloned().unwrap_or_default(),
            _ => String::new(),
        };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = (|| -> Result<CastStarted, String> {
                let server = integ::start_cast_stream_server(
                    port, &cur.id, &cur.title, &cur.artist, low)?;
                let mime = "audio/mp4";
                match &target {
                    integ::CastTarget::Dlna(r) => {
                        let label = integ::dlna_play(r, &server.url,
                            &cur.title, &cur.artist, &cur.thumb, mime)?;
                        let state = integ::dlna_transport_state(r)
                            .unwrap_or_else(|_| "tidak diketahui".into());
                        Ok(CastStarted {
                            label: format!("{} • status perangkat: {}", label, state),
                            session: None, dlna: Some(r.clone()), server,
                            fingerprint_host: String::new(),
                        })
                    }
                    integ::CastTarget::Chromecast(d) => {
                        let session = integ::chromecast_play(d, &server.url,
                            &cur.title, &cur.artist, &cur.thumb, mime, &expected_fp)?;
                        let label = session.status();
                        Ok(CastStarted {
                            label, session: Some(session), dlna: None, server,
                            fingerprint_host: d.host.clone(),
                        })
                    }
                }
            })();
            let _ = tx.send(Msg::CastStarted(res));
        });
    }

    pub(crate) fn settings_audd(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        self.settings_section(ui, "Kenali lagu dari mikrofon (AudD)", pal);
        self.note_lines(ui, &format!(
            "Rekam 8 detik dari mikrofon lalu dikenali AudD memakai token MILIKMU (audd.io). Token disimpan di vault: {}. Rekaman hanya dikirim ke AudD saat kamu mengetuk Dengarkan.",
            integ::vault_protection_label()), pal);
        let mut token = self.audd_token_input.clone();
        let hint = if self.secrets.audd_token.is_empty() {
            "Token AudD kamu".to_string()
        } else { "Token AudD tersimpan (kosongkan bila tidak diganti)".to_string() };
        let save_clicked = self.secret_row(ui, &mut token, &hint,
                                           "Simpan token AudD", pal, "audd-save");
        self.audd_token_input = token;
        if save_clicked {
            if !self.audd_token_input.trim().is_empty() {
                self.secrets.audd_token = self.audd_token_input.trim().to_string();
            }
            self.audd_token_input.clear();
            match integ::save_secrets(&store::data_dir(), &self.secrets) {
                Ok(()) => self.audd_status = "Token AudD tersimpan di vault.".into(),
                Err(e) => self.audd_status = format!("Simpan vault gagal: {}", e),
            }
        }
        ui.add_space(8.0);
        let mut buttons: Vec<(&str, &str, bool)> = vec![
            (if self.audd_busy { "Mendengarkan 8 detik…" }
             else { "Dengarkan & kenali lagu" }, "audd-listen", true)];
        if self.audd_result.is_some() {
            buttons.push(("Cari lagu ini di AdiPlay", "audd-search", false));
        }
        if !self.secrets.audd_token.is_empty() {
            buttons.push(("Hapus token AudD", "audd-forget", false));
        }
        if let Some(id) = self.btn_row(ui, pal, &buttons) {
            match id.as_str() {
                "audd-listen" if !self.audd_busy => {
                    if self.secrets.audd_token.is_empty() {
                        self.audd_status = "Simpan token AudD kamu dulu.".into();
                    } else {
                        self.audd_busy = true;
                        self.audd_result = None;
                        self.audd_status =
                            "Merekam 8 detik… dekatkan mikrofon ke sumber suara.".into();
                        let token = self.secrets.audd_token.clone();
                        let tx = self.tx.clone();
                        std::thread::spawn(move || {
                            let _ = tx.send(Msg::AuddHeard(
                                integ::audd_listen(&token, 8)));
                        });
                    }
                }
                "audd-search" => {
                    if let Some(r) = self.audd_result.clone() {
                        self.search_q = format!("{} {}", r.artist, r.title);
                        self.go(Page::Search);
                        self.do_search();
                    }
                }
                "audd-forget" => {
                    self.secrets.audd_token.clear();
                    match integ::save_secrets(&store::data_dir(), &self.secrets) {
                        Ok(()) => self.audd_status = "Token AudD dihapus dari vault.".into(),
                        Err(e) => self.audd_status = format!("Hapus token gagal: {}", e),
                    }
                }
                _ => {}
            }
        }
        if self.audd_busy {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        }
        self.status_lines(ui, &self.audd_status.clone(), pal);
    }
}

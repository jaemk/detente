//! The settings file and what it turns on and off (WORKSP-7, WORKSP-11, WORKSP-12).

use std::path::Path;
use std::process::Command as Std;
use std::time::{Duration, SystemTime};

use detente_core::command::{Command, Outcome, Request, Target};
use detente_core::settings::{Choice, Settings, ThemeChoice};
use detente_gui::settings;
use gpui::TestAppContext;
use gpui::component::theme::{Theme, ThemeMode};

fn run(cx: &mut TestAppContext, target: Target, command: Command) -> Result<Outcome, String> {
    let request = Request {
        id: 1,
        target,
        session: None,
        named: false,
        command,
    };
    let running = cx
        .update(|cx| cx.spawn(async move |cx| detente_gui::instance::run(None, request, cx).await));
    let result = cx.foreground_executor().block_test(running);
    cx.run_until_parked();
    result
}

fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let ok = Std::new("git")
        .args(["init", "-q"])
        .current_dir(dir.path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success();
    assert!(ok);
    std::fs::write(dir.path().join("a.rs"), "a\n").unwrap();
    dir
}

/// Writes `text` to `path`, dated `seconds` past the epoch so each write reads as a change.
fn write(path: &Path, text: &str, seconds: u64) {
    std::fs::write(path, text).unwrap();
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
        .unwrap();
}

fn mode(cx: &mut TestAppContext) -> ThemeMode {
    cx.update(|cx| Theme::global(cx).mode)
}

#[gpui::test]
fn raise_asks_for_attention_when_the_settings_turn_it_off(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    assert_eq!(
        run(cx, Target::Focused, Command::Raise),
        Err("no window is open".into())
    );
    let dir = repo();
    let open = Command::Open {
        repo: dir.path().to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, Target::Focused, open).unwrap();
    assert_eq!(
        run(cx, Target::Window(1), Command::Raise),
        Ok(Outcome::Raised {
            window: 1,
            raised: true
        })
    );
    cx.update(|cx| {
        settings::set(
            Settings {
                raise: false,
                ..Settings::default()
            },
            cx,
        )
    });
    assert_eq!(
        run(cx, Target::Window(1), Command::Raise),
        Ok(Outcome::Raised {
            window: 1,
            raised: false
        })
    );
}

#[gpui::test]
fn the_settings_file_is_read_again_when_it_changes(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    cx.update(|cx| settings::load(path.clone(), cx));
    assert_eq!(
        cx.update(|cx| settings::settings(cx)),
        Settings::default(),
        "no file is the defaults"
    );
    assert_eq!(mode(cx), ThemeMode::Light);
    let blinks = |cx: &mut TestAppContext| {
        cx.update(|cx| Theme::global(cx).cursor_blink.idle_timeout().is_some())
    };
    assert!(blinks(cx), "a text cursor left alone does not draw forever");

    write(&path, "theme = \"dark\"\nraise = false\n", 1000);
    assert!(cx.update(settings::reload));
    let read = cx.update(|cx| settings::settings(cx));
    assert_eq!((read.theme, read.raise), (ThemeChoice::Dark, false));
    assert_eq!(mode(cx), ThemeMode::Dark);
    assert!(blinks(cx));
    assert!(
        !cx.update(settings::reload),
        "an unchanged file is not read"
    );

    write(&path, "theme = \"purple\"\n", 2000);
    assert!(cx.update(settings::reload));
    let error = cx.update(|cx| cx.global::<settings::AppSettings>().error());
    let error = error.unwrap();
    assert!(error.contains("purple"), "{error}");
    assert!(!error.contains("config.toml"), "{error}");
    assert_eq!(
        cx.update(|cx| settings::settings(cx)).theme,
        ThemeChoice::Dark,
        "a bad file keeps the settings in effect"
    );

    write(&path, "theme = \"light\"\n", 3000);
    assert!(cx.update(settings::reload));
    assert!(cx.update(|cx| cx.global::<settings::AppSettings>().error().is_none()));
    assert_eq!(mode(cx), ThemeMode::Light);
}

#[gpui::test]
fn keys_are_bound_and_unbound_by_the_settings(cx: &mut TestAppContext) {
    use detente_gui::instance::Instance;
    use gpui::VisualTestContext;
    cx.update(detente_gui::init);
    let dir = repo();
    std::fs::write(dir.path().join("b.rs"), "b\n").unwrap();
    std::fs::write(dir.path().join("c.rs"), "c\n").unwrap();
    for path in ["a.rs", "b.rs", "c.rs"] {
        let open = Command::Open {
            repo: dir.path().to_path_buf(),
            path: path.into(),
            rev: None,
            lines: None,
            pane: None,
        };
        run(cx, Target::Focused, open).unwrap();
    }
    let (handle, workspace) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (window.handle, window.workspace.clone())
    });
    let panes = |cx: &mut VisualTestContext| cx.update(|_, cx| workspace.read(cx).panes().len());
    let set = |cx: &mut VisualTestContext, text: &str| {
        let settings = Settings::parse(text).unwrap();
        cx.update(|_, cx| settings::set(settings, cx));
        cx.run_until_parked();
    };
    let error = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| cx.global::<settings::AppSettings>().error())
    };
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.run_until_parked();
    let split = format!("{}-\\", detente_gui::SECONDARY);

    set(
        vcx,
        &format!("[keys.Workspace]\n\"alt-s\" = \"SplitRight\"\n'{split}' = \"\"\n"),
    );
    assert_eq!(error(vcx), None);
    vcx.simulate_keystrokes(&split);
    assert_eq!(panes(vcx), 1, "the default binding is removed");
    vcx.simulate_keystrokes("alt-s");
    assert_eq!(panes(vcx), 2, "the new one splits");

    set(
        vcx,
        "[keys.Workspace]\n\"alt-s\" = \"SplitRigth\"\n[keys.global]\n\"alt-q\" = \"Quit\"\n",
    );
    let message = error(vcx).unwrap();
    assert!(message.contains("keys.Workspace.\"alt-s\""), "{message}");
    assert!(message.contains("SplitRigth"), "{message}");
    vcx.simulate_keystrokes("alt-s");
    assert_eq!(panes(vcx), 2, "a binding that cannot be made is skipped");

    set(vcx, "");
    // To the first pane, which has two tabs to split.
    vcx.simulate_keystrokes(&format!("{0}-k {0}-left", detente_gui::SECONDARY));
    vcx.simulate_keystrokes(&split);
    assert_eq!(panes(vcx), 3, "without settings the defaults are back");
}

/// How well `text` reads on `background`, from 1 to 21 (WCAG's contrast ratio).
fn contrast(text: gpui::Hsla, background: gpui::Hsla) -> f32 {
    let light = |color: gpui::Hsla| {
        let color = gpui::Rgba::from(color);
        let part = |c: f32| match c <= 0.04045 {
            true => c / 12.92,
            false => ((c + 0.055) / 1.055).powf(2.4),
        };
        0.2126 * part(color.r) + 0.7152 * part(color.g) + 0.0722 * part(color.b)
    };
    let (a, b) = (light(text) + 0.05, light(background) + 0.05);
    a.max(b) / a.min(b)
}

#[gpui::test]
fn text_in_a_theme_s_colors_reads_well(cx: &mut TestAppContext) {
    use gpui::component::theme::Theme;
    cx.update(detente_gui::init);
    for name in ["light", "dark"] {
        let settings = Settings::parse(&format!("theme = \"{name}\"")).unwrap();
        cx.update(|cx| settings::set(settings, cx));
        let theme = cx.update(|cx| Theme::global(cx).clone());
        for (what, color) in [
            ("added", theme.success),
            ("removed", theme.red),
            ("warning", theme.warning),
            ("error", theme.danger),
            ("info", theme.info),
            ("green", theme.green),
            ("yellow", theme.yellow),
            ("muted", theme.muted_foreground),
        ] {
            let on = |background| contrast(color, background);
            assert!(
                on(theme.background) >= 4.5,
                "{name} {what}: {}",
                on(theme.background)
            );
            assert!(
                on(theme.sidebar) >= 4.5,
                "{name} {what}: {}",
                on(theme.sidebar)
            );
            // As a chip has it.
            let fill = detente_gui::chrome::tint(color, 0.15);
            let chip = on(theme.background.blend(fill));
            assert!(chip >= 3.9, "{name} {what} on its own fill: {chip}");
        }
    }
}

#[gpui::test]
fn colors_replace_the_theme_s_own(cx: &mut TestAppContext) {
    use gpui::Hsla;
    use gpui::component::theme::{Colorize, Theme};
    cx.update(detente_gui::init);
    let color = |hex: &str| Hsla::parse_hex(hex).unwrap();
    let keyword = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            Theme::global(cx)
                .highlight_theme
                .style("keyword")
                .and_then(|s| s.color)
        })
    };
    cx.update(|cx| settings::set(Settings::parse("theme = \"light\"").unwrap(), cx));
    let (background, primary, red) = cx.update(|cx| {
        let theme = Theme::global(cx);
        (theme.background, theme.primary, theme.red)
    });
    let default_keyword = keyword(cx);
    let set = |cx: &mut TestAppContext, text: &str| {
        let settings = Settings::parse(text).unwrap();
        cx.update(|cx| settings::set(settings, cx));
    };

    set(
        cx,
        "theme = \"light\"\n[colors.light]\nbackground = \"#102030\"\nremoved = \"#ff0000\"\n\
         [colors.light.syntax]\nkeyword = \"#00ff00\"\n[colors.dark]\nfocus = \"#0000ff\"\n",
    );
    let theme = cx.update(|cx| Theme::global(cx).clone());
    assert_eq!(theme.background, color("#102030"));
    assert_eq!(theme.red, color("#ff0000"));
    assert_eq!(
        theme.primary, primary,
        "the dark theme's colors are its own"
    );
    assert_eq!(keyword(cx), Some(color("#00ff00")));

    set(cx, "theme = \"dark\"\n[colors.dark]\nfocus = \"#0000ff\"\n");
    let theme = cx.update(|cx| Theme::global(cx).clone());
    assert_eq!(theme.primary, color("#0000ff"));
    let lighter = |theme: &Theme| theme.popover.l > theme.background.l;
    assert!(lighter(&theme), "a menu is told from what it is over");
    assert_eq!(theme.table_head_foreground, theme.muted_foreground);
    set(
        cx,
        "theme = \"dark\"\n[colors.dark]\nbackground = \"#1e1e2e\"\n",
    );
    let theme = cx.update(|cx| Theme::global(cx).clone());
    assert_eq!(theme.popover, color("#292938"), "over the background given");

    set(cx, "theme = \"light\"\n");
    let theme = cx.update(|cx| Theme::global(cx).clone());
    assert_eq!(
        (theme.background, theme.primary, theme.red),
        (background, primary, red),
        "without overrides the theme is its own again"
    );
    assert_eq!(keyword(cx), default_keyword);

    // The light theme's comments are gray, unless the settings color them.
    let comment = |cx: &mut TestAppContext, kind: &str| {
        cx.update(|cx| {
            let theme = Theme::global(cx);
            theme.highlight_theme.style(kind).unwrap().color.unwrap()
        })
    };
    for kind in ["comment", "comment.doc"] {
        let gray = comment(cx, kind);
        assert!(gray.s < 0.2, "{kind}: {gray:?}");
    }
    set(
        cx,
        "theme = \"light\"\n[colors.light.syntax]\ncomment = \"#0070ff\"\n",
    );
    assert_eq!(comment(cx, "comment"), color("#0070ff"));
}

#[gpui::test]
fn fonts_are_the_settings_or_the_code_font(cx: &mut TestAppContext) {
    use gpui::px;
    cx.update(detente_gui::init);
    let fonts = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let theme = Theme::global(cx);
            (
                theme.font_family.to_string(),
                theme.font_size,
                theme.mono_font_family.to_string(),
                theme.mono_font_size,
            )
        })
    };
    cx.update(|cx| settings::set(Settings::default(), cx));
    let (family, size, mono, mono_size) = fonts(cx);
    // Where no monospace family is installed (as on CI), the code font is the virtual
    // `.SystemUIFont`, which gpui-component renames on the theme to the family it resolves to:
    // on the test text system, whichever family registered first.
    if mono != ".SystemUIFont" {
        assert_eq!(
            family, mono,
            "the window's text is the code font by default"
        );
    }
    assert_eq!((size, mono_size), (px(13.), px(13.)));

    let set = |cx: &mut TestAppContext, text: &str| {
        let settings = Settings::parse(text).unwrap();
        cx.update(|cx| settings::set(settings, cx));
    };
    set(
        cx,
        "[font]\nfamily = \"Sans Test\"\nsize = 15\ncode_family = \"Mono Test\"\ncode_size = 16\n",
    );
    assert_eq!(
        fonts(cx),
        ("Sans Test".into(), px(15.), "Mono Test".into(), px(16.))
    );
    // Code in Markdown is drawn with the kit's own copy.
    let code = cx.update(|cx| (gpui::base::Theme::global(cx).tokens.typography.mono).to_string());
    assert_eq!(code, "Mono Test");
    let error = cx.update(|cx| cx.global::<settings::AppSettings>().error());
    assert!(
        error.is_some_and(|e| e.contains("font.code_family: `Mono Test` is not installed")),
        "a family that is not installed is said"
    );

    set(cx, "[font]\ncode_family = \"Mono Test\"\n");
    assert_eq!(
        fonts(cx),
        ("Mono Test".into(), px(13.), "Mono Test".into(), px(13.)),
        "the window's text follows the code font"
    );
    set(cx, "");
    assert_eq!(
        fonts(cx),
        (mono.clone(), px(13.), mono, px(13.)),
        "and back"
    );
}

#[gpui::test]
fn zooming_changes_both_font_sizes_until_reset(cx: &mut TestAppContext) {
    use gpui::px;
    cx.update(detente_gui::init);
    let settings = Settings::parse("[font]\nsize = 12\ncode_size = 14\n").unwrap();
    cx.update(|cx| settings::set(settings, cx));
    let sizes = |cx: &mut TestAppContext| {
        cx.update(|cx| {
            let theme = Theme::global(cx);
            (theme.font_size, theme.mono_font_size)
        })
    };
    let zoom = |cx: &mut TestAppContext, by: Option<i32>, times: usize| {
        for _ in 0..times {
            cx.update(|cx| settings::zoom(by, cx));
        }
    };

    zoom(cx, Some(1), 2);
    assert_eq!(sizes(cx), (px(14.), px(16.)));
    // A settings change keeps the zoom.
    let settings = Settings::parse("[font]\nsize = 10\ncode_size = 14\n").unwrap();
    cx.update(|cx| settings::set(settings, cx));
    assert_eq!(sizes(cx), (px(12.), px(16.)));
    // It stops once the smaller size is the smallest.
    zoom(cx, Some(-1), 20);
    assert_eq!(sizes(cx), (px(6.), px(10.)));
    zoom(cx, Some(1), 100);
    assert_eq!(sizes(cx), (px(68.), px(72.)));
    zoom(cx, None, 1);
    assert_eq!(sizes(cx), (px(10.), px(14.)));
}

#[gpui::test]
fn sequences_and_the_leader_bind_keys(cx: &mut TestAppContext) {
    use detente_gui::code::CodeView;
    use detente_gui::instance::Instance;
    use gpui::VisualTestContext;
    cx.update(detente_gui::init);
    let dir = repo();
    std::fs::write(dir.path().join("b.rs"), "b\n").unwrap();
    for path in ["a.rs", "b.rs"] {
        let open = Command::Open {
            repo: dir.path().to_path_buf(),
            path: path.into(),
            rev: None,
            lines: None,
            pane: None,
        };
        run(cx, Target::Focused, open).unwrap();
    }
    let (handle, workspace) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (window.handle, window.workspace.clone())
    });
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    let settings = Settings::parse(
        "vim = true\nleader = \"space\"\n\
         [keys.VimNormal]\n\"<leader> t\" = \"NextTab\"\n\
         [keys.VimInsert]\n\"j k\" = \"vim::Normal\"\n",
    )
    .unwrap();
    vcx.update(|_, cx| settings::set(settings, cx));
    vcx.run_until_parked();
    assert_eq!(vcx.update(|_, cx| settings::error(cx)), None);
    let shown =
        |vcx: &mut VisualTestContext| vcx.update(|_, cx| workspace.read(cx).panes()[0].active);
    assert_eq!(shown(vcx), 1);
    vcx.simulate_keystrokes("space t");
    vcx.run_until_parked();
    assert_eq!(shown(vcx), 0, "<leader> t is space t");

    let code = |vcx: &mut VisualTestContext| -> gpui::Entity<CodeView> {
        vcx.update(|_, cx| {
            workspace
                .read(cx)
                .active_view()
                .unwrap()
                .code()
                .unwrap()
                .clone()
        })
    };
    let view = code(vcx);
    let state = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| {
            let v = view.read(cx);
            (v.editor.read(cx).text().to_string(), v.vim_mode(cx))
        })
    };
    let before = state(vcx).0;
    vcx.simulate_keystrokes("i j k");
    vcx.run_until_parked();
    assert_eq!(
        state(vcx),
        (before.clone(), Some("NORMAL")),
        "jk leaves insert mode"
    );
    // A `j` that no `k` follows is typed.
    vcx.simulate_keystrokes("i j x escape");
    vcx.run_until_parked();
    assert_eq!(state(vcx), (format!("jx{before}"), Some("NORMAL")));
}

#[gpui::test]
fn the_look_is_chosen_in_the_palette_and_kept_in_the_file(cx: &mut TestAppContext) {
    use detente_gui::appearance::SetSetting;
    use detente_gui::instance::Instance;
    use detente_gui::workspace::View;
    use gpui::VisualTestContext;
    cx.update(detente_gui::init);
    let dir = repo();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "# mine\n[font]\ncode_size = 15\n").unwrap();
    cx.update(|cx| settings::load(path.clone(), cx));
    let open = Command::Open {
        repo: dir.path().to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, Target::Focused, open).unwrap();
    let (handle, workspace) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (window.handle, window.workspace.clone())
    });
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    let highlighted = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let palette = workspace.read(cx).palette.as_ref().unwrap();
            let entry = &palette.entries[palette.shown[palette.chosen]];
            (entry.title.clone(), entry.keys.clone())
        })
    };
    let in_use = Some("in use".to_owned());

    // The size in effect is highlighted, and the keys move from it; the zoom ends.
    vcx.update(|_, cx| settings::zoom(Some(4), cx));
    vcx.dispatch_action(detente_gui::ChooseCodeFontSize);
    assert_eq!(highlighted(vcx), ("15".into(), in_use.clone()));
    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    let size = vcx.update(|_, cx| gpui::component::theme::Theme::global(cx).mono_font_size);
    assert_eq!(size, gpui::px(16.));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "# mine\n[font]\ncode_size = 16\n"
    );
    vcx.dispatch_action(detente_gui::ChooseWindowFontSize);
    assert_eq!(highlighted(vcx), ("13 (default)".into(), in_use.clone()));
    vcx.simulate_keystrokes("escape");

    vcx.dispatch_action(detente_gui::ChooseCodeFont);
    let default = "Default (the system's monospace font)".to_owned();
    assert_eq!(highlighted(vcx), (default, in_use.clone()));
    vcx.simulate_keystrokes("escape");
    vcx.dispatch_action(detente_gui::ChooseWindowFont);
    let default = "Default (the code's font)".to_owned();
    assert_eq!(highlighted(vcx), (default, in_use));
    vcx.simulate_keystrokes("escape");

    // The theme, then the syntax colors of the theme shown: the dark one's own are listed
    // first.
    vcx.dispatch_action(detente_gui::ChooseTheme);
    let system = ("System (default)".to_owned(), Some("in use".to_owned()));
    assert_eq!(highlighted(vcx), system);
    // A click on the last row, dark, is the picker's alone: the view under it is as it was.
    let cursor = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| match workspace.read(cx).active_view() {
            Some(View::Code(v)) => v.read(cx).editor.read(cx).cursor_position(),
            _ => panic!("a code view"),
        })
    };
    let before = cursor(vcx);
    let picker = vcx.debug_bounds("palette").unwrap();
    let dark = gpui::point(picker.center().x, picker.bottom() - gpui::px(16.));
    vcx.simulate_click(dark, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(cursor(vcx), before);
    assert_eq!(
        vcx.update(|_, cx| Theme::global(cx).mode),
        ThemeMode::Dark,
        "it applies at once"
    );
    vcx.dispatch_action(detente_gui::ChooseSyntaxColors);
    assert_eq!(highlighted(vcx).0, "Default (the theme's own)");
    vcx.simulate_keystrokes("n o r d enter");
    vcx.run_until_parked();
    vcx.dispatch_action(detente_gui::ChooseSyntaxColors);
    assert_eq!(highlighted(vcx), ("nord".into(), Some("in use".to_owned())));
    vcx.simulate_keystrokes("escape");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "theme = \"dark\"\n# mine\n[font]\ncode_size = 16\n\n\
         [colors.dark]\nsyntax_scheme = \"nord\"\n"
    );

    // Highlighting a theme or colors shows them without writing them, and escape takes them
    // back. A change of the file meanwhile stays.
    let written = std::fs::read_to_string(&path).unwrap();
    let mode = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| Theme::global(cx).mode)
    };
    let colors = |vcx: &mut VisualTestContext| {
        vcx.run_until_parked();
        vcx.update(|_, cx| serde_json::to_value(&*Theme::global(cx).dark_theme).unwrap())
    };
    vcx.dispatch_action(detente_gui::ChooseTheme);
    vcx.run_until_parked();
    vcx.simulate_keystrokes("up");
    assert_eq!(mode(vcx), ThemeMode::Light);
    vcx.simulate_keystrokes("escape");
    assert_eq!(mode(vcx), ThemeMode::Dark);
    vcx.dispatch_action(detente_gui::ChooseTheme);
    vcx.run_until_parked();
    vcx.simulate_keystrokes("l i g h t");
    assert_eq!(
        mode(vcx),
        ThemeMode::Light,
        "what typing highlights shows too"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), written);
    let changed = written.replace("code_size = 16", "code_size = 18");
    std::fs::write(&path, &changed).unwrap();
    vcx.update(|_, cx| settings::load(path.clone(), cx));
    assert_eq!(mode(vcx), ThemeMode::Light, "still previewed");
    vcx.simulate_keystrokes("escape");
    assert_eq!(mode(vcx), ThemeMode::Dark);
    let size = vcx.update(|_, cx| Theme::global(cx).mono_font_size);
    assert_eq!(size, gpui::px(18.));
    std::fs::write(&path, &written).unwrap();
    vcx.update(|_, cx| settings::load(path.clone(), cx));

    let nord = colors(vcx);
    vcx.dispatch_action(detente_gui::ChooseSyntaxColors);
    vcx.run_until_parked();
    vcx.simulate_keystrokes("down");
    assert_ne!(colors(vcx), nord);
    vcx.simulate_keystrokes("escape");
    assert_eq!(colors(vcx), nord);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), written);

    let choice = Choice::CodeFamily("Some Mono".into());
    vcx.dispatch_action(SetSetting { choice });
    vcx.run_until_parked();
    let read = vcx.update(|_, cx| settings::settings(cx)).font;
    assert_eq!(
        (read.code_family.as_str(), read.code_size),
        ("Some Mono", 16)
    );

    // A file that cannot be read is left alone, and the window says why.
    std::fs::write(&path, "theme = \n").unwrap();
    let choice = Choice::Size(20);
    vcx.dispatch_action(SetSetting { choice });
    vcx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "theme = \n");
    let notice = vcx
        .update(|_, cx| workspace.read(cx).notice.clone())
        .unwrap();
    assert!(
        notice.starts_with("could not change the setting: "),
        "{notice}"
    );
}

#[gpui::test]
fn key_errors_stay_until_the_keys_change(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let set = |cx: &mut TestAppContext, text: &str| {
        let settings = Settings::parse(text).unwrap();
        cx.update(|cx| settings::set(settings, cx));
    };
    let bad = "[keys.Workspace]\n\"alt-q\" = \"NoSuchAction\"\n";
    set(cx, bad);
    let error = cx.update(|cx| settings::error(cx)).unwrap();
    assert!(error.contains("keys.Workspace.\"alt-q\""), "{error}");
    // A context that is not one is said too.
    set(
        cx,
        "[keys.\"Workspase > Input\"]\n\"alt-q\" = \"FindEverywhere\"\n",
    );
    let error = cx.update(|cx| settings::error(cx)).unwrap();
    assert!(error.contains("no key context `Workspase`"), "{error}");
    set(cx, bad);
    // Read again unchanged (as a reload of the file is), the error is still said.
    set(cx, bad);
    assert!(cx.update(|cx| settings::error(cx)).is_some());
    set(cx, "");
    assert_eq!(cx.update(|cx| settings::error(cx)), None);
}

#[gpui::test]
fn the_key_contexts_of_the_docs_exist(cx: &mut TestAppContext) {
    cx.update(detente_gui::init);
    let docs = include_str!("../../../docs/src/settings.md");
    let (_, listed) = docs.split_once("The contexts are ").unwrap();
    let (listed, _) = listed.split_once(". `<leader>`").unwrap();
    let names: Vec<&str> = listed.split('`').skip(1).step_by(2).collect();
    assert!(names.contains(&"Workspace") && names.contains(&"VimConflicts"));
    let keys = names
        .iter()
        .map(|name| (name.to_string(), [("alt-q".into(), "Save".into())].into()));
    let settings = Settings {
        keys: keys.collect(),
        ..Settings::default()
    };
    cx.update(|cx| {
        settings::set(settings, cx);
        assert_eq!(settings::error(cx), None);
    });
}

#[gpui::test]
fn the_settings_tab_switches_the_file_s_settings(cx: &mut TestAppContext) {
    use detente_gui::instance::Instance;
    use detente_gui::workspace::View;
    use gpui::VisualTestContext;
    cx.update(detente_gui::init);
    let dir = repo();
    let path = dir.path().join("config.toml");
    write(&path, "# mine\nvim = false # keys\n", 1);
    cx.update(|cx| settings::load(path.clone(), cx));
    let open = Command::Open {
        repo: dir.path().to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, Target::Focused, open).unwrap();
    let (handle, workspace) = cx.update(|cx| {
        let window = cx.global::<Instance>().windows[0].clone();
        (window.handle, window.workspace.clone())
    });
    let vcx = VisualTestContext::from_window(handle, cx).into_mut();
    vcx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(4000.)));

    // One tab, shown again when asked for again.
    vcx.simulate_keystrokes("secondary-,");
    vcx.run_until_parked();
    vcx.dispatch_action(detente_gui::ShowSettings);
    vcx.run_until_parked();
    vcx.update(|_, cx| {
        let workspace = workspace.read(cx);
        assert_eq!(workspace.panes()[0].tabs.len(), 2);
        let shown = workspace.active_view().unwrap();
        assert!(matches!(shown, View::Settings(_)));
        assert_eq!(shown.title(cx), "Settings");
    });

    let click = |vcx: &mut VisualTestContext, id: &'static str| {
        let bounds = vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
        let at = gpui::point(bounds.left() + gpui::px(10.), bounds.center().y);
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.run_until_parked();
    };
    click(vcx, "settings-vim");
    assert!(vcx.update(|_, cx| settings::settings(cx).vim));
    click(vcx, "settings-token-gh");
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        text,
        "# mine\nvim = true # keys\n\n[github]\ntoken = \"gh\"\n"
    );

    // A file that does not parse shows why, and offers nothing to change.
    write(&path, "vim = \n", 2);
    vcx.update(|_, cx| settings::reload(cx));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("settings").is_some());
    assert!(vcx.debug_bounds("settings-vim").is_none());
}

/// The settings tab of a window on a repository, with the settings file `text` at the path.
fn settings_tab<'a>(
    text: &str,
    cx: &'a mut TestAppContext,
) -> (
    tempfile::TempDir,
    std::path::PathBuf,
    &'a mut gpui::VisualTestContext,
) {
    use detente_gui::instance::Instance;
    cx.update(detente_gui::init);
    let dir = repo();
    let path = dir.path().join("config.toml");
    write(&path, text, 1);
    cx.update(|cx| settings::load(path.clone(), cx));
    let open = Command::Open {
        repo: dir.path().to_path_buf(),
        path: "a.rs".into(),
        rev: None,
        lines: None,
        pane: None,
    };
    run(cx, Target::Focused, open).unwrap();
    let handle = cx.update(|cx| cx.global::<Instance>().windows[0].handle);
    let vcx = gpui::VisualTestContext::from_window(handle, cx).into_mut();
    vcx.simulate_resize(gpui::size(gpui::px(1400.), gpui::px(4000.)));
    vcx.dispatch_action(detente_gui::ShowSettings);
    vcx.run_until_parked();
    (dir, path, vcx)
}

fn click(vcx: &mut gpui::VisualTestContext, id: &'static str) {
    let bounds = vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
    vcx.simulate_click(bounds.center(), gpui::Modifiers::none());
    vcx.run_until_parked();
}

/// Types `text` over what the box `id` has.
fn put(vcx: &mut gpui::VisualTestContext, id: &'static str, text: &str) {
    click(vcx, id);
    vcx.simulate_keystrokes("secondary-a backspace");
    vcx.simulate_input(text);
    vcx.run_until_parked();
}

fn press(vcx: &mut gpui::VisualTestContext, keys: &str) {
    vcx.simulate_keystrokes(keys);
    vcx.run_until_parked();
}

/// Whether the tab says why something was not written.
fn refused(vcx: &mut gpui::VisualTestContext) -> bool {
    vcx.debug_bounds("settings-refused").is_some()
}

#[gpui::test]
fn a_search_kept_in_for_you_is_removed_in_the_settings_tab(cx: &mut TestAppContext) {
    let text = "[github]\nsearches = [\"org:acme\", \"is:merged\"]\n";
    let (_dir, path, vcx) = settings_tab(text, cx);
    click(vcx, "settings-drop-search-0");
    let kept = vcx.update(|_, cx| settings::settings(cx).github.searches);
    assert_eq!(kept, ["is:merged"]);
    let written = "[github]\nsearches = [\"is:merged\"]\n";
    assert_eq!(std::fs::read_to_string(&path).unwrap(), written);
    click(vcx, "settings-drop-search-0");
    assert!(vcx.debug_bounds("settings-drop-search-0").is_none());
}

#[gpui::test]
fn a_language_servers_command_and_settings_are_edited_in_the_settings_tab(cx: &mut TestAppContext) {
    let text = "[lsp]\ndont_ask = [\"gopls\"]\n\n# mine\n[lsp.settings.rust]\n# why\na.b = 1\n";
    let (_dir, path, vcx) = settings_tab(text, cx);
    let read = || std::fs::read_to_string(&path).unwrap();
    let lsp = |vcx: &mut gpui::VisualTestContext| vcx.update(|_, cx| settings::settings(cx).lsp);

    // A command is typed as in a shell; none starts no server.
    put(vcx, "settings-server-rust", "ra 'a b");
    press(vcx, "enter");
    assert!(refused(vcx));
    put(vcx, "settings-server-rust", "ra 'a b' --x");
    press(vcx, "enter");
    assert!(!refused(vcx));
    assert_eq!(lsp(vcx).servers["rust"], ["ra", "a b", "--x"]);
    put(vcx, "settings-server-go", "");
    press(vcx, "enter");
    assert_eq!(lsp(vcx).servers["go"], [""; 0]);
    // The default, by its button or typed, is not written.
    click(vcx, "settings-server-rust-default");
    put(vcx, "settings-server-go", "gopls");
    press(vcx, "enter");
    assert!(lsp(vcx).servers.is_empty());
    assert!(vcx.debug_bounds("settings-server-rust-default").is_none());

    click(vcx, "settings-ask-gopls");
    assert!(lsp(vcx).dont_ask.is_empty());
    assert!(vcx.debug_bounds("settings-ask-gopls").is_none());

    // What a server is configured with is the file's text.
    click(vcx, "settings-server-rust-settings");
    // The end of the text, with keys that are the same on every platform.
    press(vcx, "secondary-a right");
    vcx.simulate_input("c =");
    press(vcx, "secondary-enter");
    assert!(refused(vcx));
    vcx.simulate_input(" 2");
    press(vcx, "secondary-enter");
    assert!(vcx.debug_bounds("settings-server-rust-text").is_none());
    assert!(
        read().contains("\n# mine\n[lsp.settings.rust]\n# why\na.b = 1\nc = 2\n"),
        "{}",
        read()
    );
    // Not over settings the file was given since.
    click(vcx, "settings-server-rust-settings");
    let other = "[lsp.settings.rust]\nd = 3\n";
    write(&path, other, 2);
    vcx.simulate_input("e = 4\n");
    click(vcx, "settings-server-rust-save");
    assert!(refused(vcx));
    assert_eq!(read(), other);
    click(vcx, "settings-server-rust-cancel");
    click(vcx, "settings-server-rust-settings");
    press(vcx, "secondary-a backspace");
    click(vcx, "settings-server-rust-save");
    assert!(!refused(vcx));
    assert!(lsp(vcx).settings.is_empty());
}

#[gpui::test]
fn colors_are_typed_and_picked_in_the_settings_tab(cx: &mut TestAppContext) {
    use gpui::component::{ActiveTheme as _, Colorize as _};
    let (_dir, path, vcx) = settings_tab("theme = \"dark\"\n", cx);
    let colors = |vcx: &mut gpui::VisualTestContext| {
        vcx.update(|_, cx| {
            let theme = cx.theme();
            let keyword = theme.highlight_theme.style("keyword").unwrap().color;
            let [focus, keyword] = [theme.primary, keyword.unwrap()].map(|c| c.to_hex());
            (focus, keyword)
        })
    };
    let own = colors(vcx);
    put(vcx, "settings-dark-focus", "12345");
    press(vcx, "enter");
    assert!(refused(vcx));
    // The # may be left out.
    put(vcx, "settings-dark-focus", "123456");
    press(vcx, "enter");
    assert!(!refused(vcx));
    assert_eq!(colors(vcx).0, "#123456");
    put(vcx, "settings-light-focus", "#abc");
    press(vcx, "enter");
    assert_eq!(colors(vcx).0, "#123456", "of the other theme");

    assert!(vcx.debug_bounds("settings-dark-keyword").is_none());
    click(vcx, "settings-syntax-kinds");
    put(vcx, "settings-dark-keyword", "#654321");
    press(vcx, "enter");
    assert_eq!(colors(vcx).1, "#654321");
    click(vcx, "settings-dark-keyword-default");
    click(vcx, "settings-syntax-kinds");
    assert!(vcx.debug_bounds("settings-dark-keyword").is_none());
    click(vcx, "settings-dark-focus-default");
    assert_eq!(colors(vcx), own);

    // The scheme of the theme that is not shown is chosen too.
    vcx.dispatch_action(detente_gui::ChooseSyntaxColorsOf { dark: false });
    vcx.run_until_parked();
    press(vcx, "s o l a r i z e d enter");
    let chosen = vcx.update(|_, cx| settings::settings(cx).colors);
    assert_eq!(
        chosen.light.syntax_scheme.as_deref(),
        Some("solarized-light")
    );
    assert_eq!(chosen.dark.syntax_scheme, None);

    // A color picked is written once its picker is left alone.
    let read = || std::fs::read_to_string(&path).unwrap();
    click(vcx, "settings-dark-focus-picker");
    let was = read();
    let picker = vcx.debug_bounds("settings-dark-focus-picker").unwrap();
    // One of the palette's under it.
    let at = picker.center() + gpui::point(gpui::px(88.), gpui::px(165.));
    vcx.simulate_click(at, gpui::Modifiers::none());
    vcx.run_until_parked();
    assert_eq!(read(), was);
    vcx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    vcx.run_until_parked();
    let picked = colors(vcx).0;
    assert_ne!(picked, own.0);
    let written = format!("focus = \"{}\"", picked.to_lowercase());
    assert!(read().contains(&written), "{}", read());
}

#[gpui::test]
fn key_bindings_are_found_recorded_and_removed_in_the_settings_tab(cx: &mut TestAppContext) {
    let text = "[keys.Diff]\nj = \"LineDown\" # mine\n";
    let (_dir, path, vcx) = settings_tab(text, cx);
    let read = || std::fs::read_to_string(&path).unwrap();
    let keys = |vcx: &mut gpui::VisualTestContext| vcx.update(|_, cx| settings::settings(cx).keys);
    // What `keys` in the workspace do.
    let does = |vcx: &mut gpui::VisualTestContext, keys: &str| {
        vcx.update(|_, cx| {
            let os = cx.platform_info().os;
            let keys: Vec<_> = (keys.split(' '))
                .map(|key| gpui::Keystroke::parse_with_os(key, os).unwrap())
                .collect();
            let context = gpui::KeyContext::parse("Workspace").unwrap();
            let (bound, _) = (cx.key_bindings().borrow()).bindings_for_input(&keys, &[context]);
            bound.first().map(|b| b.action().name().to_owned())
        })
    };

    // The file's own are listed, and one's keys are changed to those pressed.
    click(vcx, "settings-key-change-Diff-j-LineDown");
    press(vcx, "ctrl-k ctrl-j");
    click(vcx, "settings-keys-save");
    assert!(vcx.debug_bounds("settings-keys-keys").is_none());
    assert_eq!(read(), "[keys.Diff]\n\"ctrl-k ctrl-j\" = \"LineDown\"\n");
    // Keys pressed after are not taken.
    click(vcx, "settings-key-add-Diff-ctrl-k ctrl-j-LineDown");
    press(vcx, "x");
    click(vcx, "settings-keys-record");
    click(vcx, "settings-keys-cancel");
    let remove = "settings-key-remove-Diff-ctrl-k ctrl-j-LineDown";
    click(vcx, remove);
    assert!(keys(vcx)["Diff"].is_empty());
    assert!(vcx.debug_bounds(remove).is_none());

    // A default is found by its action, and what its keys did is removed with it.
    let default = does(vcx, "secondary-shift-p");
    assert_eq!(default.as_deref(), Some("detente::CommandPalette"));
    put(vcx, "settings-keys-find", "command palette workspace");
    let os = vcx.update(|_, cx| cx.platform_info().os);
    let p = gpui::Keystroke::parse_with_os("secondary-shift-p", os).unwrap();
    let p = format!("Workspace-{}", p.unparse(os));
    click(
        vcx,
        format!("settings-key-change-{p}-CommandPalette").leak(),
    );
    click(vcx, "settings-keys-record");
    put(vcx, "settings-keys-keys", "ctl-p");
    press(vcx, "enter");
    assert!(refused(vcx), "not keys");
    put(vcx, "settings-keys-context", "Workspase");
    put(vcx, "settings-keys-keys", "<leader> p");
    press(vcx, "enter");
    assert!(refused(vcx), "not a context");
    put(vcx, "settings-keys-context", "Workspace");
    press(vcx, "enter");
    assert!(!refused(vcx));
    assert_eq!(does(vcx, "secondary-shift-p"), None);
    assert_eq!(does(vcx, "\\ p"), default);
    // Removing both gives the default back.
    put(vcx, "settings-keys-find", "");
    click(vcx, format!("settings-key-remove-{p}-").leak());
    click(
        vcx,
        "settings-key-remove-Workspace-<leader> p-CommandPalette",
    );
    assert!(keys(vcx).values().all(|keys| keys.is_empty()));
    assert_eq!(does(vcx, "secondary-shift-p"), default);
}

#[gpui::test]
fn texts_are_typed_in_the_settings_tab_and_written_to_the_file(cx: &mut TestAppContext) {
    use gpui::VisualTestContext;
    let (_dir, path, vcx) = settings_tab("[clone]\ndir = \"/src\" # mine\n", cx);
    let read = || std::fs::read_to_string(&path).unwrap();
    let enter = |vcx: &mut VisualTestContext| press(vcx, "enter");

    // Written with enter, over what was there.
    put(vcx, "settings-clonedir", "/srv");
    assert_eq!(
        read(),
        "[clone]\ndir = \"/src\" # mine\n",
        "not while typing"
    );
    enter(vcx);
    assert_eq!(read(), "[clone]\ndir = \"/srv\" # mine\n");
    // One that cannot be is said, and kept out of the file until it is put right.
    put(vcx, "settings-clonedir", "srv");
    enter(vcx);
    assert!(refused(vcx));
    assert_eq!(read(), "[clone]\ndir = \"/srv\" # mine\n");
    click(vcx, "settings-clonedir-default");
    assert!(!refused(vcx));
    assert_eq!(read(), "[clone]\ndir = \"~/src\" # mine\n");
    assert!(vcx.debug_bounds("settings-clonedir-default").is_none());
    put(vcx, "settings-leader", "ctl-k");
    enter(vcx);
    assert!(refused(vcx));
    put(vcx, "settings-leader", "space");
    // Going elsewhere writes it too.
    click(vcx, "settings-agentcommand");
    assert!(!refused(vcx));
    vcx.update(|_, cx| assert_eq!(settings::settings(cx).leader, "space"));

    // A repository's own command is added, changed, and taken out.
    put(vcx, "settings-new-repository", "o/n");
    click(vcx, "settings-add-tests");
    assert!(refused(vcx), "no command");
    put(vcx, "settings-new-command", "make");
    enter(vcx);
    assert!(!refused(vcx));
    let tests = |vcx: &mut VisualTestContext| {
        let tests = vcx.update(|_, cx| settings::settings(cx).tests);
        tests.repositories.into_iter().collect::<Vec<_>>()
    };
    assert_eq!(tests(vcx), [("o/n".into(), "make".into())]);
    put(vcx, "settings-tests-o/n", "make test");
    enter(vcx);
    assert_eq!(tests(vcx), [("o/n".into(), "make test".into())]);
    click(vcx, "settings-tests-o/n-remove");
    assert_eq!(tests(vcx), []);
    assert!(vcx.debug_bounds("settings-tests-o/n").is_none());
    // The box that had the keys is gone, and they still do what they are bound to.
    press(vcx, "secondary-shift-p");
    assert!(vcx.debug_bounds("palette").is_some());
    press(vcx, "escape");

    // So are the pages of another tracker's tickets.
    put(vcx, "settings-new-ticket", "AB-");
    put(vcx, "settings-new-page", "https://a.example/AB");
    enter(vcx);
    assert!(refused(vcx), "nowhere for the number");
    put(vcx, "settings-new-page", "https://a.example/<num>");
    click(vcx, "settings-add-tickets");
    assert!(!refused(vcx));
    let tickets = |vcx: &mut VisualTestContext| {
        let tickets = vcx.update(|_, cx| settings::settings(cx).tickets);
        tickets.into_iter().collect::<Vec<_>>()
    };
    assert_eq!(
        tickets(vcx),
        [("AB-".into(), "https://a.example/<num>".into())]
    );
    put(vcx, "settings-ticket-AB-", "https://b.example/<num>");
    enter(vcx);
    assert_eq!(
        tickets(vcx),
        [("AB-".into(), "https://b.example/<num>".into())]
    );
    click(vcx, "settings-ticket-AB--remove");
    assert_eq!(tickets(vcx), []);

    // A host's token is from a variable once that is named.
    put(vcx, "settings-new-host", "ghe.example.com");
    enter(vcx);
    click(vcx, "settings-host-ghe.example.com-env");
    assert!(refused(vcx));
    put(vcx, "settings-variable-ghe.example.com", "GHE");
    enter(vcx);
    click(vcx, "settings-host-ghe.example.com-env");
    assert!(!refused(vcx));
    let host = vcx.update(|_, cx| settings::settings(cx).github.hosts["ghe.example.com"].clone());
    let env = detente_core::settings::TokenSource::Env;
    assert_eq!((host.token, host.token_env.as_deref()), (env, Some("GHE")));

    // What is written in the file shows, but not over what is being typed.
    put(vcx, "settings-weburl", "https://a.example");
    let file = |url: &str| format!("[web]\nurl = \"{url}\"\n[agent]\nterminal = \"kitty\"\n");
    write(&path, &file("https://b.example"), 2);
    vcx.update(|_, cx| settings::reload(cx));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("settings-agentterminal-default").is_some());
    enter(vcx);
    assert_eq!(read(), file("https://a.example"));

    // A box only gone to takes the file's too, and writes nothing over it.
    click(vcx, "settings-weburl");
    write(&path, &file("https://c.example"), 3);
    vcx.update(|_, cx| settings::reload(cx));
    vcx.run_until_parked();
    enter(vcx);
    assert_eq!(read(), file("https://c.example"));
}

#[gpui::test]
fn settings_are_found_by_what_is_typed_and_by_being_changed(cx: &mut TestAppContext) {
    let (_dir, path, vcx) = settings_tab("vim = true\n[font]\ncode_size = 15\n", cx);
    let shows = |vcx: &mut gpui::VisualTestContext, ids: &[&'static str]| -> Vec<bool> {
        (ids.iter().map(|id| vcx.debug_bounds(id).is_some())).collect()
    };
    let rows = [
        "settings-vim",
        "settings-code-size",
        "settings-side-by-side",
        "settings-to-Colors",
    ];
    assert_eq!(shows(vcx, &rows), [true; 4]);

    // Typed: a setting's name, what it does, or its key in the file, in any order.
    press(vcx, "secondary-f");
    for (typed, found) in [
        ("modal", [true, false, false, false]),
        ("size code", [false, true, false, false]),
        ("diff.side_by_side", [false, false, true, false]),
        ("Diffs", [false, false, true, false]),
        ("no such setting", [false; 4]),
    ] {
        press(vcx, "secondary-a");
        vcx.simulate_input(typed);
        vcx.run_until_parked();
        assert_eq!(shows(vcx, &rows), found, "{typed}");
    }
    click(vcx, "settings-show-all");
    assert_eq!(shows(vcx, &rows), [true; 4]);
    // Escape in the box shows all again too.
    press(vcx, "secondary-f");
    vcx.simulate_input("modal");
    press(vcx, "escape");
    assert_eq!(shows(vcx, &rows), [true; 4]);

    // Only those the file changes.
    click(vcx, "settings-changed");
    assert_eq!(shows(vcx, &rows), [true, true, false, false]);
    click(vcx, "settings-code-size-default");
    assert_eq!(shows(vcx, &rows), [true, false, false, false]);
    // One gone to by name is there whatever was looked for.
    vcx.dispatch_action(detente_gui::ShowGitHubSettings);
    vcx.run_until_parked();
    assert_eq!(shows(vcx, &rows), [true; 4]);

    // A size is changed by a pixel.
    click(vcx, "settings-code-size-larger");
    click(vcx, "settings-code-size-larger");
    click(vcx, "settings-code-size-smaller");
    assert_eq!(
        vcx.update(|_, cx| settings::settings(cx).font.code_size),
        14
    );
    write(&path, "[font]\ncode_size = 72\n", 2);
    vcx.update(|_, cx| settings::reload(cx));
    vcx.run_until_parked();
    click(vcx, "settings-code-size-larger");
    assert_eq!(
        vcx.update(|_, cx| settings::settings(cx).font.code_size),
        72
    );
}

#[gpui::test]
fn a_narrow_settings_tab_leaves_out_its_sections_list(cx: &mut TestAppContext) {
    let (_dir, _path, vcx) = settings_tab("vim = true\n", cx);
    let mut shown = |width: f32| {
        vcx.simulate_resize(gpui::size(gpui::px(width), gpui::px(4000.)));
        vcx.run_until_parked();
        let find = vcx.debug_bounds("settings-find").unwrap();
        assert!(find.right() <= gpui::px(width), "{find:?} at {width}");
        let vim = vcx.debug_bounds("settings-vim").unwrap();
        assert!(vim.left() < gpui::px(width), "{vim:?} at {width}");
        vcx.debug_bounds("settings-to-Colors").is_some()
    };
    assert_eq!(
        [shown(1400.), shown(720.), shown(1400.)],
        [true, false, true]
    );
}

#[gpui::test]
fn what_holds_text_grows_with_the_font(cx: &mut TestAppContext) {
    let (_dir, path, vcx) = settings_tab("", cx);
    vcx.simulate_resize(gpui::size(gpui::px(2400.), gpui::px(4000.)));
    // The height of a row of the tree and of what a command does, and the width of the sections'
    // list and of the settings' names.
    let mut sizes = |text: &str, seconds: u64| {
        write(&path, text, seconds);
        vcx.update(|_, cx| settings::load(path.clone(), cx));
        vcx.dispatch_action(detente_gui::CommandPalette);
        vcx.run_until_parked();
        let mut of = |id: &'static str| vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
        let sizes = [
            of("tree-a.rs").size.height,
            of("palette-doc").size.height,
            of("settings-to-Colors").size.width,
            of("settings-vim").left() - of("settings-to-Colors").right(),
        ];
        vcx.simulate_keystrokes("escape");
        sizes.map(f32::from)
    };
    let usual = sizes("", 2);
    let large = sizes("[font]\nsize = 26\n", 3);
    for (usual, large) in usual.into_iter().zip(large) {
        assert!((large - 2. * usual).abs() <= 4., "{usual} {large}");
    }
}

#[gpui::test]
fn a_setting_typed_is_written_as_its_tab_or_window_closes(cx: &mut TestAppContext) {
    let (_dir, path, vcx) = settings_tab("", cx);
    let read = || std::fs::read_to_string(&path).unwrap();
    let tabs = |vcx: &mut gpui::VisualTestContext| {
        vcx.update(|_, cx| {
            let window = &cx.global::<detente_gui::instance::Instance>().windows[0];
            window.workspace.read(cx).tabs().count()
        })
    };
    // The box still has the keys.
    put(vcx, "settings-server-go", "gopls -x");
    vcx.dispatch_action(detente_gui::CloseTab);
    vcx.run_until_parked();
    assert_eq!(tabs(vcx), 1);
    assert!(
        read().contains("go = \"gopls -x\"") || read().contains("\"-x\""),
        "{}",
        read()
    );

    // One that is refused, or is no TOML, is asked about.
    vcx.dispatch_action(detente_gui::ShowSettings);
    vcx.run_until_parked();
    put(vcx, "settings-server-go", "gopls 'x");
    vcx.dispatch_action(detente_gui::CloseTab);
    vcx.run_until_parked();
    assert!(vcx.has_pending_prompt());
    vcx.simulate_prompt_answer("Cancel");
    vcx.run_until_parked();
    assert_eq!(tabs(vcx), 2);
    put(vcx, "settings-server-go", "gopls");
    click(vcx, "settings-server-rust-settings");
    vcx.simulate_input("c =");
    assert!(!vcx.simulate_close());
    vcx.simulate_prompt_answer("Cancel");
    vcx.run_until_parked();
    assert!(refused(vcx), "it says why");
    vcx.simulate_input(" 2");
    assert!(vcx.simulate_close());
    let written = read();
    assert!(
        written.contains("[lsp.settings.rust]\nc = 2\n"),
        "{written}"
    );
    assert!(
        !written.contains("gopls"),
        "the default is not written: {written}"
    );
}

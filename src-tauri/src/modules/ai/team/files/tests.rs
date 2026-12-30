use super::*;
use crate::{
    infrastructure::{
        database::Persistence, protection::TestDataProtector,
        web_search_repository::WebSearchRepository,
    },
    modules::{
        ai::{
            AiService,
            chat::{
                AiChatService, AiProjectPathRequest, CreateAiChatGroupRequest, TeamRunInput,
                agent_tests::{fixture, mock_provider},
            },
            team::{TeamAction, TeamMember, TeamService},
        },
        web_search::WebSearchService,
    },
    tasks::TaskRegistry,
};
use TeamFileAction::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{
    fs,
    io::{Cursor, Write},
    path::PathBuf,
    sync::Arc,
};
use tokio::sync::{Semaphore, mpsc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

struct Fixture {
    root: tempfile::TempDir,
    db: Persistence,
    ai: Arc<AiService>,
    chat: AiChatService,
    service: TeamService,
    tasks: TaskRegistry,
    room: TeamRoom,
    model: String,
}

fn id() -> String {
    Uuid::new_v4().to_string()
}

impl Fixture {
    fn service(
        chat: &AiChatService,
        db: &Persistence,
        ai: &Arc<AiService>,
        tasks: &TaskRegistry,
    ) -> TeamService {
        TeamService::new(
            db,
            Arc::new(Semaphore::new(4)),
            tasks.clone(),
            chat.clone(),
            ai.clone(),
            Arc::new(WebSearchService::new(WebSearchRepository::from_persistence(db)).unwrap()),
        )
    }

    async fn new(base: &str) -> Self {
        let (root, chat, ai, model, _) = fixture(base).await;
        let db = Persistence::for_test(
            &root.path().join("team.sqlite"),
            Arc::new(TestDataProtector),
        )
        .await;
        let tasks = TaskRegistry::default();
        let service = Self::service(&chat, &db, &ai, &tasks);
        let member_id = id();
        service
            .change(TeamAction::SaveMember {
                member: TeamMember {
                    id: member_id.clone(),
                    name: "成员".into(),
                    position: "档案员".into(),
                    model_id: model.id.clone(),
                    ..Default::default()
                },
            })
            .await
            .unwrap();
        let room = TeamRoom {
            id: id(),
            name: "甲".into(),
            member_ids: vec![member_id],
            ..Default::default()
        };
        let room = service
            .change(TeamAction::SaveRoom { room })
            .await
            .unwrap()
            .rooms[0]
            .clone();
        Self {
            root,
            db,
            ai,
            chat,
            service,
            tasks,
            room,
            model: model.id,
        }
    }

    async fn close(&self) {
        self.service.shutdown();
        self.service.join().await;
        self.chat.shutdown();
        self.chat.wait_for_shutdown().await;
    }

    fn managed(&self) -> PathBuf {
        self.root.path().join("ai-team-files")
    }

    async fn run(&self, action: TeamFileAction) -> AppResult<TeamFileResult> {
        self.service
            .file(TeamFileRequest {
                room_id: self.room.id.clone(),
                generation: self.room.generation,
                action,
            })
            .await
    }

    async fn begin(&self, path: &str, size: u64) -> String {
        let TeamFileResult::Upload { upload_id, offset } = self
            .run(Begin {
                relative_path: path.to_owned(),
                size,
            })
            .await
            .unwrap()
        else {
            panic!("missing upload handle");
        };
        assert_eq!(offset, 0);
        upload_id
    }

    async fn upload(&self, path: &str, data: &[u8]) -> TeamFile {
        let upload_id = self.begin(path, data.len() as u64).await;
        let mut offset = 0;
        for chunk in data.chunks(256 * 1024) {
            let result = self
                .run(Append {
                    upload_id: upload_id.clone(),
                    offset,
                    data_base64: STANDARD.encode(chunk),
                })
                .await
                .unwrap();
            offset += chunk.len() as u64;
            assert!(
                matches!(result, TeamFileResult::Upload { offset: accepted, .. } if offset == accepted)
            );
        }
        let TeamFileResult::File { file } = self.run(Finish { upload_id }).await.unwrap() else {
            panic!("missing file");
        };
        file
    }

    async fn bytes(&self, file: &TeamFile) -> Vec<u8> {
        let mut bytes = Vec::new();
        loop {
            let result = self
                .run(Read {
                    file_id: file.id.clone(),
                    offset: bytes.len() as u64,
                })
                .await
                .unwrap();
            let TeamFileResult::Bytes {
                data_base64,
                next_offset,
                done,
            } = result
            else {
                panic!("missing file bytes");
            };
            bytes.extend(STANDARD.decode(data_base64).unwrap());
            assert_eq!(bytes.len() as u64, next_offset);
            if done {
                break;
            }
        }
        assert_eq!(bytes.len() as u64, file.size);
        bytes
    }

    async fn text(&self, file: &TeamFile) -> String {
        let TeamFileResult::Preview { text, reason } = self
            .run(Preview {
                file_id: file.id.clone(),
            })
            .await
            .unwrap()
        else {
            panic!("missing preview");
        };
        text.unwrap_or_else(|| panic!("no text for {}: {reason:?}", file.name))
    }

    fn send(&self, file: &TeamFile) -> TeamAction {
        TeamAction::Send {
            id: id(),
            room_id: self.room.id.clone(),
            generation: self.room.generation,
            text: String::new(),
            file_ids: vec![file.id.clone()],
            mentions: vec![],
            materials: vec![],
            quote_id: None,
            quote_file_id: None,
        }
    }

    async fn planner(
        &self,
        files: Vec<TeamFile>,
    ) -> AppResult<crate::modules::ai::chat::AiChatMessage> {
        let (updates, _rx) = mpsc::channel(8);
        self.chat
            .run_team_agent(
                self.ai.clone(),
                None,
                TeamRunInput {
                    page_review: None,
                    candidate_runs: Vec::new(),
                    inspect_only: false,
                    previous_runs: Vec::new(),
                    read_proof: None,
                    run_id: id(),
                    model_id: self.model.clone(),
                    skill_ids: None,
                    mcp_plugin_ids: None,
                    project_id: None,
                    prompt: "read attached group evidence".into(),
                    read_only: true,
                    planner: true,
                    source: None,
                    files,
                },
                updates,
                CancellationToken::new(),
            )
            .await
    }
}

#[tokio::test]
async fn team_file_copy_is_private_pageable_versioned_and_restored() {
    let mut fx = Fixture::new("http://127.0.0.1:1/v1").await;
    let original = fx.root.path().join("note.txt");
    fs::write(&original, b"private fixture 142").unwrap();
    let file = fx
        .upload("nested/note.txt", &fs::read(&original).unwrap())
        .await;
    fs::rename(&original, fx.root.path().join("moved.txt")).unwrap();
    assert_eq!(fx.text(&file).await, "private fixture 142");
    assert_eq!(fx.bytes(&file).await, b"private fixture 142");
    let duplicate = fx.upload("nested/note.txt", b"private fixture 142").await;
    assert_eq!(duplicate.id, file.id);
    let changed = fx.upload("nested/note.txt", b"v2").await;
    let sibling = fx.upload("other/note.txt", b"v2").await;
    assert_eq!((file.version, changed.version, sibling.version), (1, 2, 1));
    assert_ne!(changed.id, sibling.id);
    let data = vec![0xfa; 600_000];
    let binary = fx.upload("test.other", &data).await;
    assert!(binary.reason.is_some());
    assert_eq!(binary.model_input, TeamFileModelInput::Unavailable);
    assert_eq!(fx.bytes(&binary).await, data);
    assert_eq!(fx.managed().read_dir().unwrap().count(), 4);
    let snapshot = serde_json::to_string(&fx.service.snapshot(None).await.unwrap()).unwrap();
    assert!(!snapshot.contains("private fixture 142"));
    assert!(!snapshot.contains(&STANDARD.encode(b"private fixture 142")));
    assert!(!snapshot.contains("dataBase64"));
    fx.service.shutdown();
    fx.service.join().await;
    fs::write(fx.managed().join(".team-upload-abandoned.part"), b"staging").unwrap();
    fs::write(fx.managed().join(format!("{}.bin", id())), b"orphan").unwrap();
    fx.service = Fixture::service(&fx.chat, &fx.db, &fx.ai, &fx.tasks);
    assert_eq!(fx.bytes(&file).await, b"private fixture 142");
    assert_eq!(fx.managed().read_dir().unwrap().count(), 4);
    fx.run(Remove {
        file_id: file.id.clone(),
    })
    .await
    .unwrap();
    assert_eq!(
        fx.run(Preview {
            file_id: file.id.clone()
        })
        .await
        .unwrap_err()
        .code,
        "ai.team_file_unavailable"
    );
    assert_eq!(
        fx.service.change(fx.send(&file)).await.unwrap_err().code,
        "ai.team_file_unavailable"
    );
    assert_eq!(
        fs::read(fx.root.path().join("moved.txt")).unwrap(),
        b"private fixture 142"
    );
    assert_eq!(fx.managed().read_dir().unwrap().count(), 3);
    fx.service
        .change(TeamAction::DeleteRoom {
            room_id: fx.room.id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(fx.managed().read_dir().unwrap().count(), 0);
    fx.close().await;
}

#[tokio::test]
async fn team_file_rejects_foreign_handles_escape_partial_import_and_bad_replay() {
    let fx = Fixture::new("http://127.0.0.1:1/v1").await;
    let other = fx
        .service
        .change(TeamAction::SaveRoom {
            room: TeamRoom {
                id: id(),
                name: "乙".into(),
                member_ids: fx.room.member_ids.clone(),
                ..Default::default()
            },
        })
        .await
        .unwrap()
        .rooms[1]
        .clone();
    for relative_path in [
        "/outside",
        "../secret",
        "nested/../s",
        "C:/secret",
        r"dir\secret",
        "dir/NUL",
        "x:stream",
    ] {
        assert_eq!(
            fx.run(Begin {
                relative_path: relative_path.into(),
                size: 0
            })
            .await
            .unwrap_err()
            .code,
            "ai.project_path_invalid"
        );
    }
    let upload = fx.begin("first.txt", 5).await;
    let append = |body: &str| Append {
        upload_id: upload.clone(),
        offset: 0,
        data_base64: STANDARD.encode(body),
    };
    let foreign = |action| TeamFileRequest {
        room_id: other.id.clone(),
        generation: other.generation,
        action,
    };
    assert_eq!(
        fx.service
            .file(foreign(append("abc")))
            .await
            .unwrap_err()
            .code,
        "ai.team_file_unavailable"
    );
    fx.run(append("abc")).await.unwrap();
    fx.run(append("abc")).await.unwrap();
    assert_eq!(
        fx.run(append("bad")).await.unwrap_err().code,
        "ai.team_file_chunk"
    );
    let partial = fx.begin("second", 1).await;
    assert_eq!(
        fx.run(Finish { upload_id: partial })
            .await
            .unwrap_err()
            .code,
        "ai.team_file_chunk"
    );
    let cancelled = fx.begin("third", 1).await;
    fx.run(Cancel {
        upload_id: cancelled.clone(),
    })
    .await
    .unwrap();
    fx.run(Cancel {
        upload_id: cancelled,
    })
    .await
    .unwrap();
    assert_eq!(fx.managed().read_dir().unwrap().count(), 0);
    let long_path = format!("{}empty.txt", "deep/".repeat(70));
    let empty = fx.upload(&long_path, &[]).await;
    assert_eq!(empty.relative_path, long_path);
    assert!(fx.bytes(&empty).await.is_empty());
    for action in [
        Read {
            file_id: empty.id.clone(),
            offset: 0,
        },
        Preview {
            file_id: empty.id.clone(),
        },
        Remove {
            file_id: empty.id.clone(),
        },
        Artifact {
            conversation_id: id(),
            message_id: id(),
            call_id: id(),
            path: "/work/private.txt".into(),
        },
    ] {
        assert_eq!(
            fx.service.file(foreign(action)).await.unwrap_err().code,
            "ai.team_file_unavailable"
        );
    }
    let pending = fx.begin("task-cancelled", 12).await;
    assert_eq!(fx.tasks.active_counts().get("ai_team_upload"), Some(&1));
    fx.tasks.cancel(&pending);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while fx.tasks.active_counts().contains_key("ai_team_upload") {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(fx.managed().read_dir().unwrap().count(), 1);
    fx.begin("interrupted", 12).await;
    fx.close().await;
    assert!(!fx.tasks.active_counts().contains_key("ai_team_upload"));
    assert_eq!(fx.managed().read_dir().unwrap().count(), 1);
}

#[tokio::test]
async fn team_file_revalidates_project_revision_binding_and_group_generation() {
    let mut fx = Fixture::new("http://127.0.0.1:1/v1").await;
    let old = fx.upload("old.txt", b"previous grant").await;
    assert_eq!(
        fx.run(ListProject {
            relative_path: vec![],
            after: None
        })
        .await
        .unwrap_err()
        .code,
        "ai.team_file_unavailable"
    );
    let pending = fx.begin("pending.txt", 12).await;
    let group = fx
        .chat
        .create_group(CreateAiChatGroupRequest {
            remote_project: None,
            existing_directory: None,
            parent_directory: String::new(),
            create_directory: true,
            existing_group_id: None,
            name: "Project".into(),
        })
        .await
        .unwrap();
    let directory = PathBuf::from(group.project_directory.unwrap());
    fs::write(directory.join("source.txt"), b"original").unwrap();
    fs::create_dir(directory.join("folder")).unwrap();
    fs::write(directory.join("folder/source.txt"), b"other").unwrap();
    let browse = |path: Vec<String>| {
        fx.chat.list_project_files(AiProjectPathRequest {
            project_id: group.id.clone(),
            relative_path: path,
        })
    };
    let listing = browse(Vec::new()).await.unwrap();
    assert!(listing.iter().any(|item| item.name == "source.txt"));
    assert!(listing.iter().any(|item| item.name == "folder"));
    let nested = browse(vec!["folder".into()]).await.unwrap();
    assert!(nested.iter().any(|item| item.name == "source.txt"));
    assert_eq!(
        browse(vec!["..".into()]).await.err().unwrap().code,
        "ai.project_path_invalid"
    );
    assert!(
        fx.run(Project {
            relative_path: "source.txt".into()
        })
        .await
        .is_err()
    );
    let mut room = fx.room.clone();
    room.project_id = Some(group.id.clone());
    fx.room = fx
        .service
        .change(TeamAction::SaveRoom { room })
        .await
        .unwrap()
        .rooms[0]
        .clone();
    assert_eq!(
        fx.run(Preview {
            file_id: old.id.clone()
        })
        .await
        .unwrap_err()
        .code,
        "ai.team_file_unavailable"
    );
    assert!(fx.run(Finish { upload_id: pending }).await.is_err());
    let page = |path: &[&str], after| ListProject {
        relative_path: path.iter().map(|p| (*p).to_owned()).collect(),
        after,
    };
    let TeamFileResult::Entries {
        entries,
        next_after,
    } = fx.run(page(&[], None)).await.unwrap()
    else {
        panic!()
    };
    assert!(entries.iter().any(|entry| entry.name == "folder"));
    assert!(entries.iter().any(|entry| entry.name == "source.txt"));
    assert!(next_after.is_none());
    assert!(fx.run(page(&[".."], None)).await.is_err());
    assert!(
        fx.run(page(&["folder"], Some("forged".into())))
            .await
            .is_err()
    );
    let many = directory.join("many");
    fs::create_dir(&many).unwrap();
    for i in 0..5001 {
        fs::write(many.join(format!("file-{i:04}.txt")), b"").unwrap();
    }
    assert_eq!(
        browse(vec!["many".into()]).await.err().unwrap().code,
        "ai.project_entry_limit"
    );
    let mut cursor = None;
    let mut received = Vec::new();
    let mut first_page = None;
    let mut pages = 0;
    let start = std::time::Instant::now();
    let mut first_cursor = None;
    loop {
        let TeamFileResult::Entries {
            entries,
            next_after,
        } = fx.run(page(&["many"], cursor)).await.unwrap()
        else {
            panic!()
        };
        pages += 1;
        if pages == 1 {
            first_page = Some(start.elapsed());
            first_cursor = next_after.clone();
        }
        assert!(!entries.is_empty());
        received.extend(entries.into_iter().map(|entry| entry.name));
        if next_after.is_none() {
            break;
        }
        cursor = next_after;
    }
    eprintln!(
        "project browsing: pages={pages} first={first_page:?} complete={:?}",
        start.elapsed()
    );
    assert!(pages > 1);
    assert_eq!(received.len(), 5001);
    for (i, name) in received.into_iter().enumerate() {
        assert_eq!(name, format!("file-{i:04}.txt"));
    }
    assert!(fx.run(page(&["folder"], first_cursor)).await.is_err());
    let project = || Project {
        relative_path: "source.txt".into(),
    };
    let TeamFileResult::File { file } = fx.run(project()).await.unwrap() else {
        panic!()
    };
    let TeamFileResult::File { file: child } = fx
        .run(Project {
            relative_path: "folder/source.txt".into(),
        })
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(fx.text(&child).await, "other");
    assert_ne!(child.id, file.id);
    assert_eq!(child.version, 1);
    assert_eq!(child.relative_path, "folder/source.txt");
    assert!(
        fx.run(Project {
            relative_path: "folder/../source.txt".into()
        })
        .await
        .is_err()
    );
    assert_eq!(fx.text(&file).await, "original");
    assert_eq!(fx.bytes(&file).await, b"original");
    fs::write(directory.join("source.txt"), b"modified").unwrap();
    assert_eq!(
        fx.run(Preview {
            file_id: file.id.clone()
        })
        .await
        .unwrap_err()
        .code,
        "ai.team_file_changed"
    );
    assert_eq!(
        fx.service.change(fx.send(&file)).await.unwrap_err().code,
        "ai.team_file_changed"
    );
    let TeamFileResult::File { file: next } = fx.run(project()).await.unwrap() else {
        panic!()
    };
    assert_eq!(next.version, 2);
    assert_eq!(fx.text(&next).await, "modified");
    fx.run(Remove { file_id: file.id }).await.unwrap();
    assert_eq!(fs::read(directory.join("source.txt")).unwrap(), b"modified");
    #[cfg(unix)]
    {
        let private = fx.root.path().join("private.txt");
        fs::write(&private, b"secret").unwrap();
        std::os::unix::fs::symlink(&private, directory.join("link")).unwrap();
        fs::hard_link(&private, directory.join("hardlink")).unwrap();
        for relative_path in ["link", "hardlink", "../private.txt"] {
            assert!(
                fx.run(Project {
                    relative_path: relative_path.into()
                })
                .await
                .is_err()
            );
        }
    }
    fx.chat.detach_project_directory(&group.id).await.unwrap();
    for action in [
        Read {
            file_id: next.id.clone(),
            offset: 0,
        },
        Preview {
            file_id: next.id.clone(),
        },
        project(),
        page(&[], None),
    ] {
        assert_eq!(
            fx.run(action).await.unwrap_err().code,
            "ai.project_directory_unbound"
        );
    }
    assert_eq!(
        fx.service.change(fx.send(&next)).await.unwrap_err().code,
        "ai.project_directory_unbound"
    );
    assert_eq!(
        fx.planner(vec![next]).await.unwrap_err().code,
        "ai.project_directory_unbound"
    );
    fx.close().await;
}

fn zip_bytes(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in entries {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[tokio::test]
async fn team_file_originals_and_model_input_remain_distinct_for_all_formats() {
    use crate::modules::ai::domain::{AiApiFormat, ApiKeyChange, UpdateAiProviderRequest};
    use crate::modules::ai::domain::{AiModelCategory, CreateAiModelRequest};
    let mut fx = Fixture::new("http://127.0.0.1:1/v1").await;
    let wide: Vec<u8> = std::iter::once(0xfeff)
        .chain("wide-42".encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    let docx = zip_bytes(&[(
        "word/document.xml",
        "<w:document><w:p><w:t>docx-42</w:t></w:p></w:document>",
    )]);
    let pptx = zip_bytes(&[("ppt/slides/slide1.xml", "<p:sld><a:t>pptx-42</a:t></p:sld>")]);
    let xlsx = zip_bytes(&[
        ("xl/workbook.xml", "<workbook/>"),
        ("xl/sharedStrings.xml", "<sst><si><t>xlsx-42</t></si></sst>"),
        (
            "xl/worksheets/sheet1.xml",
            r#"<sheet><row><c t="s"><v>0</v></c><c><v>123</v></c></row></sheet>"#,
        ),
    ]);
    let zip = zip_bytes(&[("inside/info.txt", "archive-42")]);
    let html = "<script>window.evil = 'html-42'</script>";
    let cases: &[(&str, &[u8], &str)] = &[
        ("one.txt", &wide, "wide-42"),
        ("a.docx", &docx, "docx-42"),
        ("slide.pptx", &pptx, "pptx-42"),
        ("cells.xlsx", &xlsx, "xlsx-42"),
        ("inside.zip", &zip, "archive-42"),
        ("rows.csv", b"field,value\nabc,csv-42", "csv-42"),
        ("app.rs", b"// code-42", "code-42"),
        ("readme.md", b"# md-42", "md-42"),
        ("page.html", html.as_bytes(), "html-42"),
        ("example.json", br#"{"key":"json-42"}"#, "json-42"),
        ("example.xml", b"<node>xml-42</node>", "xml-42"),
        ("example.yaml", b"tag: yaml-42", "yaml-42"),
    ];
    let mut files = Vec::new();
    for &(name, bytes, marker) in cases {
        let file = fx.upload(name, bytes).await;
        assert_eq!(fx.bytes(&file).await, bytes);
        assert!(fx.text(&file).await.contains(marker));
        assert_eq!(file.model_input, TeamFileModelInput::Text);
        files.push(file);
    }
    let dangerous = zip_bytes(&[("../untrusted.txt", "never-readable")]);
    for (name, bytes) in [
        ("escape.zip", dangerous.as_slice()),
        ("opaque.bin", &[0xff, 0, 1][..]),
        ("audio.mp3", b"ID3audio"),
        ("video.mp4", b"not a stream"),
    ] {
        let file = fx.upload(name, bytes).await;
        assert_eq!(fx.bytes(&file).await, bytes);
        assert_eq!(file.model_input, TeamFileModelInput::Unavailable);
        assert!(file.reason.is_some());
        files.push(file);
    }
    assert!(!fx.root.path().join("untrusted.txt").exists());
    let provider_id = fx
        .ai
        .resolve_chat_model(Some(&fx.model))
        .await
        .unwrap()
        .provider_id;
    let (base, requests, server) = mock_provider().await;
    fx.ai
        .update_provider(UpdateAiProviderRequest {
            id: provider_id,
            name: "Mock".into(),
            icon: None,
            base_url: base,
            api_format: AiApiFormat::ChatCompletions,
            api_key_change: ApiKeyChange::Unchanged,
        })
        .await
        .unwrap();
    let result = fx.planner(files).await.unwrap();
    assert_eq!(
        result.status,
        crate::modules::ai::chat::AiChatMessageStatus::Completed,
        "{:?}",
        result.agent_failure_code
    );
    {
        let requests = requests.lock();
        assert_eq!(requests.len(), 1);
        let messages = requests[0]["messages"].to_string();
        for &(_, _, marker) in cases {
            assert!(messages.contains(marker), "missing {marker}");
        }
        assert!(messages.contains("opaque.bin") && messages.contains("unavailable"));
        assert!(!messages.contains("never-readable"));
        assert!(!messages.contains("ID3audio"));
    }

    let mut output = Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(1, 1)
        .write_to(&mut output, image::ImageFormat::Png)
        .unwrap();
    let png = output.into_inner();
    let photo = fx.upload("cat.png", &png).await;
    assert_eq!(photo.preview, TeamFilePreview::Image);
    let pdf_data = b"%PDF-1.4\n%pdf-marker-42\n%%EOF";
    let pdf = fx.upload("doc.pdf", pdf_data).await;
    assert_eq!(pdf.model_input, TeamFileModelInput::File);
    for file in [&photo, &pdf] {
        let error = fx.planner(vec![file.clone()]).await.unwrap_err();
        assert_eq!(error.code, "ai.model_no_vision");
    }
    assert_eq!(requests.lock().len(), 1);
    let model = fx.ai.resolve_chat_model(Some(&fx.model)).await.unwrap();
    let mut config = model.config;
    config.capabilities.supports_vision = true;
    fx.model = fx
        .ai
        .create_model(CreateAiModelRequest {
            provider_id: model.provider_id,
            api_key_id: None,
            model_id: "test-vision".into(),
            display_name: "Vision".into(),
            icon: None,
            category: AiModelCategory::Multimodal,
            is_default: false,
            config,
        })
        .await
        .unwrap()
        .id;
    let result = fx.planner(vec![photo, pdf]).await.unwrap();
    assert_eq!(
        result.status,
        crate::modules::ai::chat::AiChatMessageStatus::Completed,
        "{:?}",
        result.agent_failure_code
    );
    {
        let requests = requests.lock();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[1]["model"], "test-vision");
        let actual = requests[1]["messages"].to_string();
        assert!(actual.contains(&STANDARD.encode(&png)));
        assert!(actual.contains(&STANDARD.encode(pdf_data)));
    }
    fx.close().await;
    server.abort();
    let _ = server.await;
}

#[tokio::test]
async fn team_file_concurrent_publication_serializes_versions_and_cleans_duplicates() {
    let fx = Fixture::new("http://127.0.0.1:1/v1").await;
    let (first, duplicate) = tokio::join!(
        fx.upload("concurrent.txt", b"same"),
        fx.upload("concurrent.txt", b"same")
    );
    assert_eq!(first.id, duplicate.id);
    assert_eq!(first.version, 1);
    assert_eq!(fx.managed().read_dir().unwrap().count(), 1);
    let (left, right) = tokio::join!(
        fx.upload("concurrent.txt", b"left"),
        fx.upload("concurrent.txt", b"right")
    );
    let mut versions = [left.version, right.version];
    versions.sort_unstable();
    assert_eq!(versions, [2, 3]);
    assert_eq!(fx.bytes(&first).await, b"same");
    assert_eq!(fx.bytes(&left).await, b"left");
    assert_eq!(fx.bytes(&right).await, b"right");
    assert_eq!(fx.managed().read_dir().unwrap().count(), 3);
    fx.close().await;
}

#[tokio::test]
async fn team_file_retained_artifact_export_checks_bytes_and_keeps_originals() {
    let fx = Fixture::new("http://127.0.0.1:1/v1").await;
    let store = FileStore::new(&fx.chat, Arc::new(Semaphore::new(4)));
    let artifact = TeamFileArtifact {
        conversation_id: id(),
        message_id: id(),
        call_id: "publish".into(),
        path: "/work/output/final.md".into(),
    };
    let bytes = b"official delivery marker";
    let file = store
        .prepare(
            fx.room.clone(),
            id(),
            FileOrigin::Artifact(artifact.clone(), STANDARD.encode(bytes), "final.md".into()),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(file.relative_path, "work/output/final.md");
    assert_eq!(file.artifact, Some(artifact.clone()));
    assert_eq!(file.source, TeamFileSource::Artifact);
    let mut state = TeamState {
        rooms: vec![fx.room.clone()],
        files: vec![file.clone()],
        ..Default::default()
    };
    let saved = serde_json::to_value(&state).unwrap();
    assert!(saved.get("removedArtifacts").is_none());
    state = serde_json::from_value(saved).unwrap();
    assert_eq!(
        state.known_artifact(&fx.room, &artifact).unwrap().id,
        file.id
    );
    let mut replay = file.clone();
    replay.id = id();
    for _ in 0..3 {
        let previous = state
            .register_file_version(&fx.room, &replay, Some("final.md"))
            .unwrap();
        assert_eq!(previous.id, file.id);
        assert_eq!(state.files.len(), 1);
    }
    let mut draft = replay.clone();
    draft.artifact.as_mut().unwrap().call_id = "draft".into();
    assert!(
        state
            .register_file_version(&fx.room, &draft, Some("draft.md"))
            .is_err()
    );
    assert_eq!(state.files.len(), 1);
    let mut other = fx.room.clone();
    other.id = id();
    assert!(state.remove_file_version(&other, &file.id).is_err());
    assert!(state.removed_artifacts.is_empty());
    assert_eq!(
        state.remove_file_version(&fx.room, &file.id).unwrap().id,
        file.id
    );
    assert!(state.remove_file_version(&fx.room, &file.id).is_err());
    let saved = serde_json::to_string(&state).unwrap();
    assert!(!saved.contains(&artifact.path));
    assert!(!saved.contains(&artifact.message_id));
    state = serde_json::from_str(&saved).unwrap();
    assert!(state.known_artifact(&fx.room, &artifact).is_none());
    assert!(state.artifact_removed(&fx.room, &artifact));
    assert!(
        state
            .register_file_version(&fx.room, &replay, Some("final.md"))
            .is_err()
    );
    assert!(state.files.is_empty());
    assert!(!state.artifact_removed(&other, &artifact));
    other = fx.room.clone();
    other.generation += 1;
    assert!(!state.artifact_removed(&other, &artifact));
    other = fx.room.clone();
    other.project_id = Some(id());
    assert!(!state.artifact_removed(&other, &artifact));
    let mut later = artifact.clone();
    later.call_id = "publish-2".into();
    assert!(!state.artifact_removed(&fx.room, &later));
    later = artifact.clone();
    later.path = "/work/output/second.md".into();
    assert!(!state.artifact_removed(&fx.room, &later));
    state
        .change(TeamAction::DeleteRoom {
            room_id: fx.room.id.clone(),
        })
        .unwrap();
    assert!(state.removed_artifacts.is_empty());
    let target = fx.root.path().join("download.md");
    let temp = store
        .stage_download(&file, target.clone(), CancellationToken::new())
        .await
        .unwrap();
    assert!(!target.exists());
    store.publish_download(temp, target.clone()).await.unwrap();
    assert_eq!(fs::read(&target).unwrap(), bytes);
    assert!(
        store
            .stage_download(
                &file,
                fx.managed().join("new.bin"),
                CancellationToken::new()
            )
            .await
            .is_err()
    );
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let before = fx.root.path().read_dir().unwrap().count();
    assert!(
        store
            .stage_download(&file, target.clone(), cancelled)
            .await
            .is_err()
    );
    let mut bad_hash = file.clone();
    bad_hash.sha256 = "wrong".into();
    assert!(
        store
            .stage_download(&bad_hash, target.clone(), CancellationToken::new())
            .await
            .is_err()
    );
    assert_eq!(before, fx.root.path().read_dir().unwrap().count());
    assert_eq!(fs::read(&target).unwrap(), bytes);
    assert!(
        fx.run(Read {
            file_id: file.id.clone(),
            offset: 0
        })
        .await
        .is_err()
    );
    assert!(
        fx.run(Artifact {
            conversation_id: artifact.conversation_id,
            message_id: artifact.message_id,
            call_id: artifact.call_id,
            path: artifact.path,
        })
        .await
        .is_err()
    );
    store.remove(vec![file]).await.unwrap();
    assert_eq!(fx.managed().read_dir().unwrap().count(), 0);
    assert_eq!(fs::read(&target).unwrap(), bytes);
    fx.close().await;
}

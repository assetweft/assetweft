use super::*;

fn triangle_clips(recovery: [f32; 4], aliased: bool) -> Vec<u8> {
    let mut bin = Vec::new();
    let mut views = Vec::new();
    let mut append = |bytes: &[u8]| {
        let index = views.len();
        views.push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":bytes.len()}));
        bin.extend(bytes);
        index
    };
    let floats = |values: &[f32]| {
        values
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<_>>()
    };
    let positions = append(&floats(&[0., 0., 0., 1., 0., 0., 0., 1., 0.]));
    let joints = append(&[0; 12]);
    let weights = append(&floats(&[1., 0., 0., 0.].repeat(3)));
    let idle_clock = append(&floats(&[0., 4.]));
    let idle_pose = append(&floats(&[0.; 6]));
    let sweep_clock = append(&floats(&recovery));
    let sweep_pose = append(&floats(&[0., 0., 0., 0., 1., 0., 0., 0.5, 0., 0., 0., 0.]));
    if aliased {
        views.push(views[sweep_clock].clone());
    }
    let mut json = serde_json::to_vec(&json!({
        "asset":{"version":"2.0"},
        "scene":0,"scenes":[{"nodes":[0,1]}],
        "nodes":[{"mesh":0,"skin":0},{}],"skins":[{"joints":[1]}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0,"JOINTS_0":1,"WEIGHTS_0":2}}]}],
        "buffers":[{"byteLength":bin.len()}],"bufferViews":views,
        "accessors":[
            {"bufferView":positions,"componentType":5126,"type":"VEC3","count":3,"min":[0,0,0],"max":[1,1,0]},
            {"bufferView":joints,"componentType":5121,"type":"VEC4","count":3},
            {"bufferView":weights,"componentType":5126,"type":"VEC4","count":3},
            {"bufferView":idle_clock,"componentType":5126,"type":"SCALAR","count":2,"min":[0],"max":[4]},
            {"bufferView":idle_pose,"componentType":5126,"type":"VEC3","count":2},
            {"bufferView":sweep_clock,"componentType":5126,"type":"SCALAR","count":4,"min":[0],"max":[recovery[3]]},
            {"bufferView":sweep_pose,"componentType":5126,"type":"VEC3","count":4}
        ],
        "animations":[
            {"name":"Idle_Loop","samplers":[{"input":3,"output":4}],
             "channels":[{"sampler":0,"target":{"node":1,"path":"translation"}}]},
            {"name":"InPlace_Sweep","samplers":[{"input":5,"output":6}],
             "channels":[{"sampler":0,"target":{"node":1,"path":"translation"}}]}
        ],
    })).unwrap();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut glb = b"glTF".to_vec();
    glb.extend(2_u32.to_le_bytes());
    glb.extend(
        u32::try_from(28 + json.len() + bin.len())
            .unwrap()
            .to_le_bytes(),
    );
    for (kind, bytes) in [(b"JSON", json), (b"BIN\0", bin)] {
        glb.extend(u32::try_from(bytes.len()).unwrap().to_le_bytes());
        glb.extend(kind);
        glb.extend(bytes);
    }
    glb
}

#[test]
fn cli_local_retime_enforces_locked_bytes_and_remeasures_before_current_cas() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path();
    let db = path.join("library.sqlite");
    let cli = |status, group: &str, action: &str, args: &[&OsStr]| {
        let mut call = vec![
            group.as_ref(),
            action.as_ref(),
            "--db".as_ref(),
            db.as_os_str(),
        ];
        call.extend_from_slice(args);
        let (out, reply) = candidate_invoke(&call);
        assert_eq!(out.status.code(), Some(status), "{reply}");
        reply
    };
    let record = |name: &str, value: Value| {
        let p = path.join(name);
        fs::write(&p, serde_json::to_vec(&value).unwrap()).unwrap();
        p
    };
    let commit = |id: &str, input: &str, bytes: &[u8]| {
        let file = path.join(format!("{id}.glb"));
        fs::write(&file, bytes).unwrap();
        let metadata = record(
            &format!("{id}.json"),
            json!({
                "asset_id":"triangle","version_id":id,"content_hash":sha256(bytes),"input_id":input,
                "source":"LOCAL_PROJECT_EDIT","authorization":"test-owned synthetic triangle",
                "authorized":true,"license_id":"test","usage_scope":"LOCAL_TEST_ONLY",
                "source_format":"glb","contract_version":"1.0.0","presence":"UNKNOWN"
            }),
        );
        cli(
            0,
            "catalog",
            "commit-object",
            &[
                "--version".as_ref(),
                metadata.as_os_str(),
                "--file".as_ref(),
                file.as_os_str(),
                "--expected-len".as_ref(),
                bytes.len().to_string().as_ref(),
            ],
        );
    };
    let contract = json!({"contract_id":"LOCAL_MOTION_RETIME_STRUCTURE_V1","max_component_bytes":16777216,"required_quality":[]});
    let proposal = |id: &str, candidate: &str| {
        record(
            &format!("proposal-{id}.json"),
            json!({
                "id":id,"base_version":"base","candidate_version":candidate,"expected_revision":0,
                "lock_mode":"BYTE","editable":["motion"],"contract":contract
            }),
        )
    };
    let base = triangle_clips([0., 0.625, 1., 1.5], false);
    let edited = triangle_clips([0., 0.625, 1.375, 2.375], false);
    let bad_key = triangle_clips([0., 0.625, 1.5, 2.375], false);
    cli(0, "library", "init", &[]);
    commit("base", "triangle-source", &base);
    commit("edited", "triangle-source", &edited);
    commit("wrong-key", "triangle-source", &bad_key);
    commit("wrong-origin", "unrelated", &edited);
    commit(
        "aliased",
        "triangle-source",
        &triangle_clips([0., 0.625, 1.375, 2.375], true),
    );
    let initialized = cli(
        0,
        "candidate",
        "initialize",
        &[
            "--version-id".as_ref(),
            "base".as_ref(),
            "--contract".as_ref(),
            record("contract.json", contract.clone()).as_os_str(),
        ],
    );
    assert_eq!(initialized["results"]["current"]["revision"], 0);
    let edit = proposal("retime", "edited");
    cli(
        0,
        "candidate",
        "schedule-local-motion-retime",
        &["--proposal".as_ref(), edit.as_os_str()],
    );
    let workflow = cli(
        0,
        "workflow",
        "status",
        &["--run-id".as_ref(), "retime".as_ref()],
    );
    assert_eq!(
        workflow["results"]["steps"],
        json!([{"id":"motion","state":"pending","raw":null,"evidence":null}])
    );
    for (candidate, reason) in [
        ("wrong-key", "recovery retime"),
        ("aliased", "overlapping sweep view"),
        ("wrong-origin", "source identity"),
    ] {
        let p = proposal(candidate, candidate);
        let reply = cli(
            2,
            "candidate",
            "propose",
            &["--proposal".as_ref(), p.as_os_str()],
        );
        assert!(
            reply["errors"][0]["message"]
                .as_str()
                .unwrap()
                .contains(reason),
            "{reply}"
        );
    }
    for p in [edit, proposal("stale", "edited")] {
        cli(
            0,
            "candidate",
            "propose",
            &["--proposal".as_ref(), p.as_os_str()],
        );
    }
    let object = path.join("objects").join(sha256(&edited));
    fs::write(&object, &bad_key).unwrap();
    let attempt = |code, id: &str| {
        cli(
            code,
            "candidate",
            "attempt",
            &["--candidate-id".as_ref(), id.as_ref()],
        )
    };
    let drift = attempt(6, "retime");
    assert_eq!(drift["status"], "INTERNAL");
    assert_eq!(drift["errors"][0]["message"], "IO: Corrupt");
    assert_eq!(
        cli(
            0,
            "candidate",
            "receipt",
            &["--candidate-id".as_ref(), "retime".as_ref()]
        )["results"]["receipt"],
        Value::Null
    );
    fs::write(&object, &edited).unwrap();
    let accepted = attempt(0, "retime");
    assert_eq!(
        accepted["results"]["receipt"]["Accepted"]["current"]["revision"],
        1
    );
    let stale = attempt(1, "stale");
    assert_eq!(stale["errors"][0]["code"], "CONFLICT");
    let result = cli(
        0,
        "catalog",
        "materialize-export",
        &["--version-id".as_ref(), "edited".as_ref()],
    );
    assert_eq!(
        fs::read(path.join(result["results"]["relative_path"].as_str().unwrap())).unwrap(),
        edited
    );
}

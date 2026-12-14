// Run an evaluation WAV through the same file-transcription service as the desktop app.
use malimana::transcription::{recovery::RecoveryStore, Input, Transcriber};
use std::{
    env, io,
    path::{Path, PathBuf},
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let retain = args.get(3).is_some_and(|flag| flag == "--checkpoint");
    if args.len() != 3 && !(args.len() == 4 && retain) {
        return Err("usage: evaluate_meeting INPUT.wav MODEL OUTPUT.json [--checkpoint]".into());
    }
    let local = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../.local");
    let scratch = tempfile::tempdir()?;
    let service = Transcriber::new(
        local.join("models/whisper"),
        local.join("malimana.app/Contents/Resources/engine/asr/whisper-cli"),
        scratch.path().to_path_buf(),
    );
    let media = service.select(&PathBuf::from(&args[0]))?;
    let model = args[1].to_str().ok_or("invalid model name")?;
    let store = RecoveryStore(scratch.path().join("progress.sqlite3"));
    let result = service
        .run_file(
            Input::Selected(&media.id),
            model,
            retain.then_some((&store, None)),
            |_| Ok(()),
            |_| Ok(()),
            |_| {},
        )
        .await?;
    let output = PathBuf::from(&args[2]);
    let folder = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut stage = tempfile::NamedTempFile::new_in(folder)?;
    serde_json::to_writer(stage.as_file_mut(), &result.draft)?;
    stage.persist_noclobber(output).map_err(io::Error::from)?;
    service.shutdown().await;
    Ok(())
}

"""The upstream microWakeWord notebook as one resumable script, for "Hey Jimmy".

Differences from the notebook: more positive samples at several speaking speeds,
and a set of sound-alike phrases trained as "not the wake word" so "Jimmy",
"hey Jim", "hey Jamie" etc. don't wake it.
"""
import os
import subprocess
import sys
os.environ["PYTHONPATH"] = os.path.abspath("piper-sample-generator") + os.pathsep + os.environ.get("PYTHONPATH", "")
from pathlib import Path

import numpy as np
import scipy.io.wavfile
import yaml
from tqdm import tqdm

STEPS = int(os.environ.get("STEPS", "10000"))
WAKE = "hey jimmy"
ALIKE = ["jimmy", "hey jim", "hey jamie", "hey jenny", "hey kimmy", "hey gimme", "hey timmy", "hey jimbo", "hey jiminy", "a gym", "hey there"]
GEN_MODEL = "piper-sample-generator/models/en_US-libritts_r-medium.pt"


def stage(name):
    print(f"--- {name}", flush=True)


def generate(text, out, count, batch=50):
    if Path(out).exists() and len(list(Path(out).glob("*.wav"))) >= count:
        return
    subprocess.run([sys.executable, "-m", "piper_sample_generator", text, "--model", GEN_MODEL, "--max-samples", str(count),
                    "--batch-size", str(batch), "--max-speakers", "800", "--length-scales", "0.8", "1.0", "1.2",
                    "--output-dir", out], check=True)


stage("positive samples")
generate(WAKE, "samples/wake", 3000)
stage("sound-alike samples")
for phrase in ALIKE:
    generate(phrase, f"samples/alike/{phrase.replace(' ', '_')}", 200)

stage("augmentation audio")
import datasets  # noqa: E402

if not Path("mit_rirs").exists():
    Path("mit_rirs_tmp").mkdir(exist_ok=True)
    for row in tqdm(datasets.load_dataset("davidscripka/MIT_environmental_impulse_responses", split="train", streaming=True)):
        name = row["audio"]["path"].split("/")[-1]
        scipy.io.wavfile.write(f"mit_rirs_tmp/{name}", 16000, (row["audio"]["array"] * 32767).astype(np.int16))
    os.rename("mit_rirs_tmp", "mit_rirs")


def to_16k(src_glob_root, pattern, out, ext):
    if Path(out).exists():
        return
    tmp = out + "_tmp"
    Path(tmp).mkdir(exist_ok=True)
    ds = datasets.Dataset.from_dict({"audio": [str(p) for p in Path(src_glob_root).glob(pattern)]})
    ds = ds.cast_column("audio", datasets.Audio(sampling_rate=16000))
    for i in tqdm(range(len(ds))):
        try:
            row = ds[i]
        except Exception as e:  # a few files in these sets don't decode
            print("skip", e)
            continue
        name = row["audio"]["path"].split("/")[-1].replace(ext, ".wav")
        scipy.io.wavfile.write(f"{tmp}/{name}", 16000, (row["audio"]["array"] * 32767).astype(np.int16))
    os.rename(tmp, out)


if not Path("audioset/audio").exists():
    Path("audioset").mkdir(exist_ok=True)
    # The dataset is published as parquet shards now; one shard (~700 MB) is plenty of background noise.
    subprocess.run("wget -q -O audioset/09.parquet https://huggingface.co/datasets/agkphysics/AudioSet/resolve/main/data/bal_train/09.parquet", shell=True, check=True)
    import pyarrow.parquet as pq
    table = pq.read_table("audioset/09.parquet")
    col = next(n for n in table.column_names if "bytes" in str(table.schema.field(n).type))
    Path("audioset/audio_tmp").mkdir(exist_ok=True)
    for i, a in enumerate(table.column(col).to_pylist()):
        if a and a.get("bytes"):
            ext = Path(a.get("path") or "x.flac").suffix or ".flac"
            Path(f"audioset/audio_tmp/{i:05d}{ext}").write_bytes(a["bytes"])
    del table
    os.rename("audioset/audio_tmp", "audioset/audio")
    os.remove("audioset/09.parquet")
to_16k("audioset/audio", "**/*.flac", "audioset_16k", ".flac")
if not Path("fma/fma_small").exists():
    Path("fma").mkdir(exist_ok=True)
    subprocess.run("wget -q -O fma/fma_xs.zip https://huggingface.co/datasets/mchl914/fma_xsmall/resolve/main/fma_xs.zip && cd fma && unzip -q fma_xs.zip", shell=True, check=True)
to_16k("fma/fma_small", "**/*.mp3", "fma_16k", ".mp3")

stage("features")
from mmap_ninja.ragged import RaggedMmap  # noqa: E402
from microwakeword.audio.augmentation import Augmentation  # noqa: E402
from microwakeword.audio.clips import Clips  # noqa: E402
from microwakeword.audio.spectrograms import SpectrogramGeneration  # noqa: E402

augmenter = Augmentation(
    augmentation_duration_s=3.2,
    augmentation_probabilities={"SevenBandParametricEQ": 0.1, "TanhDistortion": 0.1, "PitchShift": 0.1, "BandStopFilter": 0.1,
                                "AddColorNoise": 0.1, "AddBackgroundNoise": 0.75, "Gain": 1.0, "RIR": 0.5},
    impulse_paths=["mit_rirs"], background_paths=["fma_16k", "audioset_16k"],
    background_min_snr_db=-5, background_max_snr_db=10, min_jitter_s=0.195, max_jitter_s=0.205,
)


def features(src, pattern, out):
    if Path(out, "done").exists():
        return
    clips = Clips(input_directory=src, file_pattern=pattern, max_clip_duration_s=None, remove_silence=False,
                  random_split_seed=10, split_count=0.1)
    for split, name, repeat, slide in [("training", "train", 2, 10), ("validation", "validation", 1, 10), ("testing", "test", 1, 1)]:
        Path(out, split).mkdir(parents=True, exist_ok=True)
        gen = SpectrogramGeneration(clips=clips, augmenter=augmenter, slide_frames=slide, step_ms=10)
        RaggedMmap.from_generator(out_dir=f"{out}/{split}/wakeword_mmap", sample_generator=gen.spectrogram_generator(split=name, repeat=repeat),
                                  batch_size=100, verbose=True)
    Path(out, "done").touch()


features("samples/wake", "*.wav", "features/wake")
features("samples/alike", "**/*.wav", "features/alike")

stage("negative datasets")
Path("negative_datasets").mkdir(exist_ok=True)
for fname in ["dinner_party", "dinner_party_eval", "no_speech", "speech"]:
    if not Path("negative_datasets", fname).exists():
        subprocess.run(f"wget -q -O negative_datasets/{fname}.zip https://huggingface.co/datasets/kahrendt/microwakeword/resolve/main/{fname}.zip"
                       f" && unzip -q negative_datasets/{fname}.zip -d negative_datasets && rm negative_datasets/{fname}.zip", shell=True, check=True)

stage(f"training {STEPS} steps")
neg = lambda d, w, strat="random": {"features_dir": d, "sampling_weight": w, "penalty_weight": 1.0, "truth": False, "truncation_strategy": strat, "type": "mmap"}
config = {
    "window_step_ms": 10,
    "train_dir": "trained_models/hey_jimmy",
    "features": [
        {"features_dir": "features/wake", "sampling_weight": 2.0, "penalty_weight": 1.0, "truth": True, "truncation_strategy": "truncate_start", "type": "mmap"},
        {**neg("features/alike", 2.0), "truncation_strategy": "truncate_start"},
        neg("negative_datasets/speech", 10.0),
        neg("negative_datasets/dinner_party", 10.0),
        neg("negative_datasets/no_speech", 5.0),
        neg("negative_datasets/dinner_party_eval", 0.0, "split"),
    ],
    "training_steps": [STEPS], "positive_class_weight": [1], "negative_class_weight": [20], "learning_rates": [0.001],
    "batch_size": 128, "time_mask_max_size": [0], "time_mask_count": [0], "freq_mask_max_size": [0], "freq_mask_count": [0],
    "eval_step_interval": 500, "clip_duration_ms": 1500,
    "target_minimization": 0.9, "minimization_metric": None, "maximization_metric": "average_viable_recall",
}
Path("training_parameters.yaml").write_text(yaml.dump(config))
subprocess.run([sys.executable, "-m", "microwakeword.model_train_eval", "--training_config=training_parameters.yaml",
                "--train", "1", "--restore_checkpoint", "1", "--test_tf_nonstreaming", "0", "--test_tflite_nonstreaming", "0",
                "--test_tflite_nonstreaming_quantized", "0", "--test_tflite_streaming", "0", "--test_tflite_streaming_quantized", "1",
                "--use_weights", "best_weights", "mixednet", "--pointwise_filters", "64,64,64,64", "--repeat_in_block", "1, 1, 1, 1",
                "--mixconv_kernel_sizes", "[5], [7,11], [9,15], [23]", "--residual_connection", "0,0,0,0",
                "--first_conv_filters", "32", "--first_conv_kernel_size", "5", "--stride", "3"], check=True)
print("model:", "trained_models/hey_jimmy/tflite_stream_state_internal_quant/stream_state_internal_quant.tflite")

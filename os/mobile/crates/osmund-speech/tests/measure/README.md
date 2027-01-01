# Measuring how many words are wrong

    python -I fetch.py <folder>
    cargo run --release -p osmund-speech --example measure -- <model> 1:0,4:0,4:1.5 <names, one to a line> <folder>/data/16k/*/*.wav <folder>/data/names/*.wav > said
    python score.py <folder> said

The published weights are in `checkpoints/float32/en-ru-uk` of huggingface.co/TelegramMessenger/TinyASR, commit
`0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239`. `../data/make.py` says how the engine is compared with the published network.
The recordings are other people's voices under CC BY-SA 4.0. They are not in this repository, and nobody here was recorded.

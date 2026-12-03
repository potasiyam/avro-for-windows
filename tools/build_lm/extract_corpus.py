# Extract TituLM parquet shards to plain-text lines and split train/eval.
# Usage: python extract_corpus.py <in.parquet>... --train out_train.txt --eval out_eval.txt
# Documents are flattened to ONE LINE each (newlines -> space): build_lm
# treats a line as a context boundary, and a document is the natural unit.

import argparse
import pyarrow.parquet as pq

ap = argparse.ArgumentParser()
ap.add_argument("parquet", nargs="+")
ap.add_argument("--train", required=True)
ap.add_argument("--eval", required=True)
args = ap.parse_args()

n = 0
with open(args.train, "w", encoding="utf-8") as tr, open(args.eval, "w", encoding="utf-8") as ev:
    for path in args.parquet:
        pf = pq.ParquetFile(path)
        col = None
        for name in ("text", "content", "document"):
            if name in pf.schema_arrow.names:
                col = name
                break
        if col is None:
            raise SystemExit(f"no text column in {path}; columns: {pf.schema_arrow.names}")
        for batch in pf.iter_batches(batch_size=2000, columns=[col]):
            for v in batch.column(0):
                if v is None:
                    continue
                line = " ".join(str(v).split())  # flatten newlines/tabs
                if line:
                    n += 1
                    (ev if n % 20 == 0 else tr).write(line + "\n")
        print(f"{path}: done, cumulative lines {n}")
print(f"total lines {n} (eval = every 20th)")

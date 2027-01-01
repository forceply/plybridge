#!/usr/bin/env python3
"""Deterministic authored corpus, no copied real games or private data.
Portable: varied legal game trees, NAGs, headers, no comments.
Annotated: same base games with literal comments incl. before-move and initial.
Do not compare absolute speed across the profiles; compare each exact input.
"""
import argparse
from pathlib import Path
p=argparse.ArgumentParser(description=__doc__)
p.add_argument("path",type=Path)
p.add_argument("--games",type=int,default=100_000)
p.add_argument("--profile",choices=("portable","annotated"),required=True)
a=p.parse_args()
if not 1<=a.games<=10_000_000:p.error("game count out of range")
# Explicitly authored, short legal opening sequences and alternate branches.
lines=[
 "1. e4 $1 e5 2. Nf3 Nc6 3. Bb5 a6 (3... Nf6 4. O-O) 4. Ba4 Nf6 5. O-O Be7",
 "1. d4 d5 2. c4 $1 e6 (2... c6 3. Nc3) 3. Nc3 Nf6 4. Bg5 Be7 5. e3 O-O",
 "1. c4 e5 2. Nc3 Nf6 3. g3 d5 (3... Bb4 4. Bg2) 4. cxd5 Nxd5 5. Bg2 Nb6",
 "1. Nf3 d5 2. g3 Nf6 3. Bg2 g6 (3... e6 4. O-O) 4. O-O Bg7 5. d3 O-O",
 "1. e4 c5 2. Nf3 d6 3. d4 cxd4 4. Nxd4 Nf6 (4... Nc6 5. Nc3) 5. Nc3 a6",
 "1. e4 e6 2. d4 d5 3. Nc3 Nf6 (3... Bb4 4. e5) 4. e5 Nfd7 5. f4 c5",
]
with a.path.open("x",encoding="utf-8",newline="\n") as f:
 for i in range(a.games):
  body=lines[i%len(lines)]
  if a.profile=="annotated":
   if i%3==0:body=body.replace("2. ","2. {Consider the next developing move.} ",1)
   elif i%3==1:body="{Training note: compare the two branches.} "+body
   else:body=body.replace("3. ","{Keep the central tension.} 3. ",1)
  result=("*","1-0","0-1","1/2-1/2")[i%4]
  f.write(f'[Event "Synthetic tournament {i%29}"]\n[Site "Synthetic venue {i%17}"]\n[Date "{2023+i%4}.{1+i%12:02}.{1+i%28:02}"]\n[Round "{i%15+1}"]\n[White "Synthetic player {i%173}"]\n[Black "Synthetic player {(i+13)%173}"]\n[Result "{result}"]\n[WhiteElo "{1600+i%700}"]\n[BlackElo "{1600+(i*3)%700}"]\n[FixtureIndex "{i+1}"]\n\n{body} {result}\n\n')

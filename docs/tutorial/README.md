# Tutorials

Step-by-step pages for a first study with OpenKeito: each starts from an example of
`examples/`, runs it, reads the summary, draws the waveforms in Python and then changes the
model. Read them in order; every page names what it assumes from the ones before.

| Page | You learn to | Time |
|---|---|---|
| [0. Install and the first run](00-first-run.md) | build the command and the Python package, validate and run a model, read `summary.json`, plot a column | 15 min (plus the build) |
| [1. An electrolyzer behind a rectifier](01-electrolyzer.md) | run a stack behind a grid-following rectifier on a grid, size the stack, find the operating point of the rectifier, command the power of the stack | 20 min |
| [2. A 10 MW electrolysis plant, alkaline and PEM](02-electrolyzer-plant.md) | turn a PEM cell published in the Tafel form into the coefficients of the stack, size an alkaline and a PEM stack for 10 MW, check the ratings and the modulation index, step the power, judge the double-layer capacitance | 30 min |
| [3. A PEM stack that heats itself](03-electrolyzer-thermal.md) | make the temperature of a stack a control signal, build its heat balance from control blocks, pass the temperature through a `sampler` to keep the matrix from being factorized at every step, check the stack against the equations at the temperature of the run, read W272 | 25 min |

Planned: grid faults and weak grids with an electrolyzer; then a data center, a grid-forming
converter, synchronous machines, line energization, lightning surges and a model from a
power flow.

## Scripts, figures and tests

Each page has a script beside it that makes its figures and prints the numbers the page
quotes, run from the root of the repository:

```sh
python docs/tutorial/01_electrolyzer.py                # writes docs/tutorial/figures/t1_*.png
python docs/tutorial/01_electrolyzer.py --out figs     # or elsewhere
```

The scripts need the Python package and matplotlib (`python -m pip install ".[paper]"`).
`python/tests/test_tutorial.py` runs them and checks every number of the pages, so a
change of the solver that moves a number fails the tests until the page is updated.

The figures follow one style ([tutorial_style.py](tutorial_style.py)): one quantity per
panel and at most three series, each axis labelled with a symbol and its unit, the time of
an event as a dotted line, and a title that says what the figure shows; the caption under
it says what to read from it.

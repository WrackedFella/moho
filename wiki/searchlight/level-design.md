# Level design guide

How to build a Searchlight level, and how to judge one. Work down the page to build; use each
rule's check to judge.

Source: [GDD §5.1](game-design-document.md#51-what-a-level-must-do), `searchlight/src/game/grounds.rs`
(ground names), `moho_level/src/nav/build.rs` (enemy walk area).

**Where this page ends.** GDD §5.1 says what a level must *be*: the nine tenets, primary threat, pace, size,
anomaly fields and what a dungeon is. This page says how to *build* one that way. A rule is written in one of the
two and the other links to it. If a rule here clashes with a tenet, the tenet wins.

**Who decided each rule**

| Mark | Meaning |
|---|---|
| **Justin** | Justin's own rule, in their words or close to them |
| **Approved** | We wrote it, Justin approved it |
| **Proposed** | Not decided. Trial it, but don't fail a level on it |

Checks and distances are starting values until a walk has tested them. A walk can change a number; only Justin
changes a rule. Proposed rules name what they rest on; the evidence is weighed in the
[level research](https://claude.ai/artifact/MfTGR48jKa1tWoXA27C2JX). "Excerpt" means we saw only a search summary of the
source. The DayZ distances are ours, measured from the building positions
[Bohemia publishes for server owners](https://github.com/BohemiaInteractive/DayZ-Central-Economy); the ranges depend on how
close buildings must stand to count as one place (75 to 150 m).

## Order of work

```mermaid
flowchart LR
    B["1 Brief<br/>a sentence on each basic"] --> P["2 Plan<br/>to scale, with sight lines"]
    P --> G["3 Ground<br/>landforms and roads"]
    G --> K["4 Plain blocks<br/>buildings, big obstacles"]
    K --> C["5 Contents<br/>loot, cover, anomalies, lairs"]
    G -. a walk fails .-> P
    K -. a walk fails .-> P
```

**Approved.** Each step is approved before the next, because a cliff moves in seconds on paper and in hours once
things stand on it.

1. *Brief:* the reason, theme, depth and primary threat, a sentence each. A sketch drawn by hand, terrain
   included, is optional (Justin, 2027-01-02). If there is one, the plan starts from it.
2. *Plan:* Claude draws the level to scale with heights, routes and named places. The plan shows what each height
   sees, a plan of each building worth holding, and, with a sketch, a list of everything added or changed. It goes
   back and forth until Justin approves it.
3. *Ground:* the landforms and roads alone, loaded in the game and walked.
4. *Plain blocks:* buildings and large obstacles, walked and checked against the tenets.
5. *Contents:* only then loot points, cover, anomalies and lairs.

Each check below names the first step at which it can be run. Run it again at every later step.

## Every level (G)

**G1. Ground suits what happens on it.** Towns, bases, trading places and travel routes (roads, railways) are flat,
clear to read and easy to walk. Places to fight break up lines of sight, give cover and hide threats. Uneven
terrain can do that, and so can obstacles on flat ground, such as the wagons in a rail yard. Flat, empty ground is
only for crossing (tenet 7).
- *Check (plan):* mark every named place "safe", "travel" or "fight". No fight place is flat and empty, and no safe
  place needs a climb to cross.
- **Justin**

**G2. A building worth holding is planned from both sides.** For whoever holds it: two or three firing spots at
windows or doors, cover inside, and a second room to fall back to. For whoever attacks: at least two ways in, one of
them out of sight of the firing spots, and a last piece of cover within about 10 m of each. The same plan serves
enemies in the building and a player defending it.
- *Check (plan):* draw the view from each firing spot. One way in stays outside all of them.
- **Approved**, from Justin's ask that a building held by enemies has cover

**G3. Enemies can get to every fight.** They can't vault, climb or use ladders yet (GDD §3.3). Every place worth
fighting over has a walkable way in, and a perch only the player can reach is rare and deliberate.
- *Check (blocks):* each fight place has a way in with no ladder, ledge or door under 1.6 m. List the player-only
  perches, with a reason for each.
- **Approved.** *Proposed exception:* a short cut enemies can't take isn't a perch and needn't be rare. Bungie kept
  such moves under 5 s in Halo 3

**G4. Small plants decorate, and never pass for cover.** Decoration stays under 0.3 m. GDD §4.11 says when a taller
plant may still be decoration, and what must be soft cover instead.
- *Check (contents):* lie down behind the thickest decoration. You feel exposed, and you are.
- **Justin**

**G5. Ground and walls read as what they are.** Dirt looks like dirt, rock like rock, grass like grass. Stone is
plain rough gray. Grass is sparse and patchy, and none grows inside a building, so the ground under a building is
bare.
- *Check (blocks):* name every surface from a screenshot. No grass shows through a floor.
- **Justin**

**G6. A fight has a safe side and a front.** On each of the two to four ways in, the player meets cover to recover
behind, then open ground, then the enemy's side. With one way in there is no choice (tenet 6); with many more there
is no front. This cover comes before the fight; G2's last piece is at the wall.
It has to last through a reload or a bandage, and it stands in clusters with open ground between them, not in an even
scatter.
- *Check (plan):* mark the three parts for each way in. The cover comes before the first spot an enemy post can see.
- **Proposed.** [Bungie's Halo 3 slides](https://archive.org/details/GDC2008Zak);
  [Gears of War 3's Trenches](https://media.gdcvault.com/gdc2012/slides/Jim_Brown_LevelDesignInADay_LegacyOfFail.pdf)
  failed once with no front and once with no flank. In Hullett's study, two choke points with many enemies and no cover
  raised neither tension nor challenge as intended: taking cover away is not a way to make a fight harder

**G7. Each place and room has one lopsided feature.** A cliff, a big wall or a machine stands on one side only, so a
player who has spun around in a fight still knows which way they face.
- *Check (blocks):* from two screenshots taken inside it, a player says which way each one looks.
- **Proposed.** The same Bungie slides

**G8. Some places are only for looting, and who is there changes.** The level places no fight there. Groups come and go,
because NPCs want the same finds and the same roof (GDD §4.10), so a visit may meet a friend, an enemy, a mutant, an
animal or nobody, and the loot may be there or already gone. They are smaller than the places made for fighting, and
they give a slow trip its rests and its detours.
- Nobody home is a common result, or every stop becomes a shooting gallery. It is never a certain one, or the player
  stops being careful.
- The player can tell before going in, if they look: a light, a voice, tracks, an open door (tenet 8).
- A level has a few; more is fine if walks feel empty. In DayZ's Chernarus, Livonia and Sakhal, places of one to four
  buildings outnumber villages and towns by two to four to one.
- It suits a chance meeting: two ways out, a window or door counted, somewhere to hide, and a view of whoever walks up.
- It says what happened there, and its find is modest: worth the detour, never the reason for the trip.
- *Check (contents):* the plan marks each one. It is one or two rooms, or a spot crossed in about 10 s at a walk
  (20 m), and smaller than every fight place in the level. Nothing built into it says "always safe" or "always held".
- **Justin** for the empty places, their size against fights, and groups that come and go; **Proposed** for the rest.
  At STALKER 2's launch players complained of large sites and bases with nobody in them, and of finds not worth the
  trip (excerpts): keep these small, and the find useful. In DayZ an empty house is tense because another player may
  come. Here NPCs who come and go do that, so until they exist these places may feel flat

## Open levels (O): exploring outdoors, with fights

**O1. Big landforms first, small bumps last.** A level has two to four landforms a player could name: an escarpment,
a valley, a river, a field of rocks. Each one does a job: it closes a route, funnels it, hides it or looks over it.
- *Check (ground):* a player can tell the named places apart by their ground alone. The same rolling hills in different
  colours fail.
- **Justin** for the landforms and the failure; **Approved** for the count and the jobs

**O2. High ground is planned, not left over.** The plan says what each height looks over and whether it is for
scouting or for shooting.
- *Scouting* looks over a place the player is about to choose a way into, from about 150 to 300 m. It pays in
  knowledge: guards, routes, dangers.
- *Shooting* looks over a place worth fighting for. Whoever is below has cover within about 5 s of any open spot,
  because enemies answer only to about 100 m (GDD §4.11).
- Every height has a price (a slow or exposed way up, or standing against the sky), ground it can't see, and two
  walkable ways up, unless only the player is meant to reach it.
- No height sees every named place, and none looks into the middle of a base or trading place.
- *Check (plan):* compute what each height sees from the ground heights, and read the four points off the map.
- **Approved**, from Justin's ask to plan when high ground is used. A study of 39 players backs the price: giving the
  player a sniping spot lowered the pace or the challenge each time, even where the designers meant to raise the pace
  ([Hullett 2012](https://users.soe.ucsc.edu/~ejw/dissertations/Ken-Hullett-dissertation.pdf), chapter 7)

**O3. Near a fight, no spot on a route is exposed from every side.** Tenet 7 measures distance to cover and misses
this: cover 5 m away is little use when it has no safe side. It covers routes within about 100 m of a fight place, as
far as an enemy shoots (GDD §4.11). Bridges, heights and safe places are exempt.
- *Check (plan):* every 20 m along such a route, look in eight directions. Something blocks the view within about 50 m
  in at least three. Mend a failure with one landform or a cluster of cover (G6), never with a scatter of walls.
- **Proposed.** [DICE on Battlefield 2042's maps](https://www.ea.com/games/battlefield/battlefield-2042/community/battlefield-core-feedback-maps-kick-off)
  (excerpt): they also found their largest maps too big and the walk between goals too long, but for a game about
  constant battle, so we take their rule for fights and not their spacing. The numbers are ours. Held to
  every route in Lowwater it failed 102 of 289 samples and cost about 80 extra walls, so it was narrowed

**O4. The ground hides the next place, then shows it.** Big landforms are seen from afar and steer the player.
Middle-sized ones block the view between neighbouring places until the player rounds or tops them. Places pull
unequally: evenly spread towers felt like a guided tour in Nintendo's tests. O2 limits what a height sees; this is about the routes.
- *Check (ground):* at steps along a main route, compute how much of the next place shows. It stays near nothing, then
  rises at one clear moment. The level's one or two biggest landmarks are exempt.
- **Proposed.** [Nintendo's talk on Zelda's terrain](https://gist.github.com/idbrii/e39fe96279aa1670319bfa521d907399)
  (fan translation)

**O5. Quiet stretches hold something to notice.** Not a fight: a wreck, a view, tracks, a far sound, a choice of
path. Quiet is wanted (GDD §5.1, Pace); empty is not.
- *Check (contents):* on each route, no more than about 200 m (105 s at a walk, 33 s at a jog) passes without
  one. Most are cheap scenery, not places. The way back from the farthest place can be a different way.
- **Proposed.** Rests most on STALKER 2, the closest game to ours. Its named places stand only about 160 to 230 m from the
  nearest other (ours, measured on a fan map), yet at launch players
  called it empty and
  [Shacknews](https://www.shacknews.com/article/142276/stalker-2-heart-of-chornobyl-review-score) disliked the
  walks back (excerpts). Update 2.0 gave
  [campfires, bus stops and other places](https://crosspadgaming.com/reviews/stalker-2-update-2-0-back-to-zone) people
  and mutants whether or not the player is near, and
  [one tester](https://overclock3d.net/reviews/software/stalker-2-patch-2-0-tested-huge-improvements/) found the world
  much improved without constant firefights (excerpts). That points to life on the way as the cure, not closer places. Some players
  [defend the quiet](https://www.gamepressure.com/newsroom/stalker-2s-late-game-content-struggles-is-the-zone-too-empty-many/z9793f)
  for its loneliness, and because it makes a sudden fight hit harder (excerpts). Also
  [The Witcher 3's 40 s rule](https://www.tweaktown.com/news/59420/witcher-3s-40-second-rule-kept-players-engaged/index.html)
  (excerpt), which is 75 m at our walk and 240 m at our jog. Justin wants it sparser; the distance is ours. DayZ, a niche
  game, supports the spacing only: 190 to 330 m from one building or cluster to the nearest other, 400 to 730 m from
  village to village (medians)

**O6. Plants follow water, shade and the level's history.** Reeds and thickets where it is wet, patches with bare
ground between them where it is dry, old trees only where trees could stand before the change, and a belt of shrubs
and young trees at a wood's edge.
- *Check (plan):* the plant map has a reason for each zone. None is an even spread.
- **Proposed.** [Plant research](https://claude.ai/artifact/8D654HGozFhxPDhdyDzyZw), from studies of drained lake
  beds and forest edges

**O7. Roads are for meeting people.** NPCs and the player walk the same roads (GDD §4.10), so a long walk can end in a
talk, a trade or a fight. Each main road has one or two spots where that would go well: a crossroads, a bridge, a
shelter.
- At such a spot the player sees a walker coming from more than about 100 m, where being noticed takes about 30 s (GDD
  §4.11), and can get off the road and out of sight within about 5 s. To meet, hide or go around is then a choice.
- Nobody appears close by. People walk in from the edge, in view or already on their way.
- *Check (ground):* from each spot, measure the view along the road (over 100 m) and the distance to the nearest place
  out of sight (10 m at a walk).
- **Proposed**, from Justin's wish for chance encounters on the road. STALKER 2 was criticised at launch for
  [enemies appearing close behind the player](https://noisypixel.net/stalker-2-heart-of-chornobyl-review/) (excerpt), and
  its [first big patch](https://www.shacknews.com/article/142610/stalker-2-patch-notes-1-1) fixed that, kept people
  walking to their goals out of sight and showed them from farther off (excerpt). It can't be tried until NPCs walk the
  roads

Trunks are not cover in a sight check. In the tree trial, 88% of a standing person was still visible through 50 m of
old wood on flat ground. Low crowns, young edges and uneven ground hide people.

## Corridor levels (C): dungeons and other tight interiors

GDD §5.1 says what a dungeon is for. Few rules about its rooms are decided, so all of these are proposals.

**C1. Views are short, and a straight run is never bare.** This is how tenet 7 reads indoors. Most views stay under
30 m, where an enemy notices a standing player in about 1.5 s, and none passes 50 m. A straight corridor has a recess,
side door or bend at least every 12 m (2 s at a jog), because in 2.4 m of width there is nowhere to step aside.
- *Check (plan):* measure the longest view in each room, and the gaps along each corridor.
- **Proposed.** Our numbers, from GDD §4.11 and the pace. The Galleries' longest view is 46 m

**C2. A room for a fight has two doors, and no one spot holds both.** One spot that covers both makes the second way in
worthless (tenet 6). Somewhere in the room the player can also move a few metres unseen, to come out elsewhere.
- *Check (plan):* draw the view from every post and piece of cover. None reaches both doors, and one stretch of about
  4 m between two pieces of cover is out of every post's view.
- **Proposed.** The unseen move is from the Bungie slides; the doors are our reasoning from tenet 6

**C3. The player can tell what is behind a door before committing.** At each choice of ways, every way looks, sounds
or smells different, and each danger shows in the one it belongs to (tenet 8).
- *Check (blocks):* standing at the choice, a new player says something true about each way.
- **Proposed.** Our reasoning from tenet 8. The Galleries' gate room tries it with three passages

**C4. Rooms take turns: tight and wide, fight and no fight.** No two rooms look alike, and no more than two in a row
ask the same thing of the player. A generated dungeon needs hand-made rooms at its key points for this.
- *Check (blocks):* label each room along each route with its size and what the player does there. Three equal labels
  in a row fail. From a screenshot of any room, a player who has been through once points to it on the plan.
- **Proposed.** Half-Life 2's pacing, from the
  [GDC China 2014 pacing workshop](https://media.gdcvault.com/gdcchina14/presentations/833762_JoelBurgess_MattScott_LeePerry_3_Pacing_EN.pdf);
  player complaints about Oblivion's look-alike dungeons (excerpts)

**C5. One way in can be walked unheard.** On concrete a walking step carries about 8 m and a jogging one 30 m, and a
wall halves it (GDD §4.11). Slow play should pay indoors too.
- *Check (contents):* draw an 8 m circle along one way in, 4 m through walls. It reaches no guard post before the
  player can see that guard.
- **Proposed.** Our numbers, from GDD §4.11

**C6. The goal is seen before it can be reached.** A window, grating or drop shows the last room, or its light, on the
way there. With the short way out at the end (GDD §5.1, Dungeons), the player never walks back through cleared rooms.
- *Check (plan):* one sight line reaches the last room from a place the player passes before it.
- **Proposed.** The [layout workshop](https://media.gdcvault.com/gdcchina14/presentations/833762_JoelBurgess_MattScott_LeePerry_2_Layout_EN.pdf)
  of the same series

Nobody we found gives trustworthy room sizes. Ours come from walking the Galleries.

## Kit numbers

**Approved** as starting values (GDD §9 Q31), worked out from today's movement settings and not yet walked. Vaulting
and climbing aren't built, so the rows that rest on them may move.

| Piece | Start with | Why |
|---|---|---|
| Floor grid | 4 m, with 2 m halves and 0.5 m steps | Matches the floor height, so pieces turn and stack |
| Floor to floor | 4 m | A climb from a jump reaches about 3.4 m, so this wall keeps the player out |
| Single door | 1.6 m wide, 2.2 m tall | The body is 0.81 m by 1.83 m. In the first block-out enemies found no path through 1.2 m, and did from 1.4 m |
| Corridor, double door | 2.4 m wide | Two bodies pass |
| Low cover, window sill | 1.2 m | Hides a crouched body (1.15 m), clears a standing eye (1.63 m), can be vaulted (up to 1.45 m) |
| Full cover | 2 m or more | Taller than a standing body; above 2.3 m a climb needs a jump |
| Crouch gap / crawl gap | 1.4 m / 0.7 m tall | Each fits its stance and stops the one above it |
| Stairs | 0.2 m rise, 0.3 m tread | 20 steps to a floor |
| Ladder | 0.6 m between rails, a rung every 0.3 m, 1.5 m tall or more | One size reads at a glance, and the hands meet the rails |
| Walkable slope | under 45° | The limit for enemy paths |
| Gap to jump / gap that stops the player | up to 4 m / 7 m or more | By calculation a level jump covers about 4.3 m at a jog and 5.8 m at a sprint |

## What the game can't do yet

Plan around these, and remove a row when its issue closes.

| Limit | So, for now |
|---|---|
| Enemies can walk on a level up to about 345 m square; a larger one with enemy spawns doesn't load ([#1885](https://github.com/WrackedFella/moho/issues/1885)) | Large levels go without enemies |
| One bad spot in the enemy walk area, such as a thin free-standing post or dense trees, stops a level with enemies loading ([#1887](https://github.com/WrackedFella/moho/issues/1887)) | Load the level after each batch of props |
| A level can't place lamps, so a roofed one is flat gray | Block out a dungeon without its roof |
| A ground name the game doesn't know draws plain gray. It knows `grass`, `dirt`, `stone`, `rock` and `reeds` | Use those names |
| Each triangle has one ground, so borders come out blocky on a coarse grid ([#1612](https://github.com/WrackedFella/moho/issues/1612)) | Cut the mesh along paths and ground borders |
| No anomaly, creature or nightly reset exists | Use rough stand-ins |

## How a rule changes

Walks decide, not plans. In Hullett's study, spaces built on purpose to change pace, tension or challenge often didn't.

1. A walk in the game tests it, at a named spot that tests only that rule.
2. Write what happened in the thread that owns the level. "It felt exposed" counts.
3. A number moves in a PR to this page. A rule is adopted, reworded or dropped only when Justin says so, and its mark
   changes in the same PR. Dropped rules are deleted; the PR keeps the reason.

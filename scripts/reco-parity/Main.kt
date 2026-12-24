package iad1tya.echo.music.playlistimport
import iad1tya.echo.music.reco.*
import iad1tya.echo.music.playback.NoRepeatKey
import iad1tya.echo.music.api.AiPlaylistConstraints
import com.music.innertube.models.*
import java.io.File
import java.util.Random

const val US = "\u001f"; const val RS = "\u001e"
fun s(x: Any?): String = when (x) {
  null -> "~"
  is Collection<*> -> "[" + x.joinToString("|") { s(it) } + "]"
  is Pair<*, *> -> s(x.first) + ">" + s(x.second)
  is Boolean -> if (x) "1" else "0"
  else -> x.toString()
}
fun intent(i: MusicRequestIntent.Intent) = listOf(i.styles.sorted(), i.excludedStyles.sorted(), i.excludedTerms, i.christian, i.language, i.year, i.era, i.best, i.count, i.likeArtist, i.cleanPrompt, i.eraRange?.let { it.from to it.to }, i.secular, i.faithFromName).joinToString(";") { s(it) }
fun parsed(p: MusicRequestQuery.Parsed) = listOf(p.query, p.preferPlaylists, p.decade, p.language, p.trending).joinToString(";") { s(it) }
fun ask(a: MusicRequestKaraoke.Ask?) = a?.let { listOf(it.subject, it.words, it.instrumental, it.styleOnly).joinToString(";") { s(it) } } ?: "~"
fun info(g: MusicStyle.GenreInfo) = s(g.style) + ";" + s(g.family)

val one: List<Pair<String, (String) -> String>> = listOf(
  "from_text" to { t -> s(MusicStyle.fromText(t)) },
  "styles_in" to { t -> s(MusicStyle.stylesIn(t).toList()) },
  "phrases_in" to { t -> s(MusicStyle.phrasesIn(t)) },
  "without_styles" to { t -> MusicStyle.withoutStyles(t) },
  "umbrella" to { t -> s(MusicStyle.umbrellaStylesIn(t).toList()) },
  "from_genre" to { t -> info(MusicStyle.fromGenre(t)) },
  "learned_genre" to { t -> s(MusicStyle.learnedFromGenre(t)) },
  "kids" to { t -> s(MusicStyle.isKidsContent(t)) },
  "artist_name_style" to { t -> s(MusicStyle.fromArtistName(t)) },
  "sub_style_word" to { t -> s(MusicStyle.isSubStyleWord(t)) },
  "christian" to { t -> s(GenreLane.laneOf(t) != null) },
  "faith_artist" to { t -> s(GenreLane.faithArtistText(t)) },
  "keyword_christian" to { t -> s(GenreLane.isKeywordChristian(t, t, null)) },
  "style_family" to { t -> s(GenreLane.styleFamily(t)) },
  "christian_genre" to { t -> s(GenreLane.isChristianGenre(t)) },
  "language" to { t -> s(TitleLanguage.detect(t)) },
  "live" to { t -> s(LiveVersion.isLive(t, null)) },
  "key" to { t -> NoRepeatKey.of(t, "Juan Luis Guerra 4.40") + "/" + NoRepeatKey.queueOf(t, t) + "/" + NoRepeatKey.versionOf(t, "X") },
  "lead_in" to { t -> MusicRequestQuery.withoutLeadIn(t) },
  "build" to { t -> parsed(MusicRequestQuery.build(t)) },
  "residual" to { t -> MusicRequestQuery.residualBeyondCategory(t) },
  "theme_only" to { t -> s(MusicRequestQuery.isThemeOnly(t)) },
  "residual_words" to { t -> s(MusicRequestQuery.residualWords(t)) },
  "name_residual" to { t -> MusicRequestQuery.nameResidual(t) },
  "solo" to { t -> s(AiPlaylistConstraints.extractSoloArtist(t)) },
  "intent" to { t -> intent(MusicRequestIntent.parse(t, 2026)) },
  "live_pref" to { t -> s(MusicRequestLive.preference(t)) + ";" + MusicRequestLive.searchPrompt(t) + ";" + MusicRequestLive.withoutLiveWords(t) },
  "karaoke" to { t -> ask(MusicRequestKaraoke.parse(t)) },
  "personal" to { t -> s(MusicRequestPersonal.parse(t)) },
  "spelling" to { t -> MusicRequestSpelling.correct(t) },
  "words" to { t -> MusicRequestWords.normalize(t, 2026) },
  "era" to { t -> MusicRequestEra.normalize(t) },
  "moment" to { t -> s(MusicRequestMoods.hasMoment(t)) + s(MusicRequestMoods.momentWords(t)) },
  "faith" to { t -> s(MusicRequestMoods.requiresChristianContent(t)) + s(MusicRequestMoods.looksChristian(t)) + s(MusicRequestMoods.looksChristianArtist(t)) },
  "groups" to { t -> s(MusicRequestMoods.conceptGroupsFor(t, MusicRequestQuery.build(t), listOf("mexicana"))) },
  "wants_instrumental" to { t -> s(MusicRequestInstrumental.wantsInstrumental(t)) + s(MusicRequestInstrumental.isInstrumental(t, null, listOf(t))) + s(MusicRequestInstrumental.isInstrumental(t)) },
  "titles" to { t -> Gen.dedupKey(t, "Ab ") + ";" + Gen.baseTitleKey(t) + ";" + s(Gen.isVersionTitle(t)) },
  "type_ahead" to { t -> s(MusicRequestTypeAhead.candidates(t, 0).map { it.text }) },
  "variants" to { t -> s(MusicRequestFocusFilter.artistVariants(t)) },
  "evidence" to { t -> s(MusicStyle.fromText(t)?.let { ArtistStyleMemory.evidenceOf(t, null, it) }) },
  "region" to { t -> s(MusicRequestRegion.group(t)) + MusicRequestRegion.searchWord(t) },
)
val two: List<Pair<String, (String, String) -> String>> = listOf(
  "refine" to { a, b -> s(MusicRequestRefine.combine(a, b, "Karol G")?.prompt) + ";" + s(MusicRequestRefine.combine(a, b, null, true)?.prompt) },
  "list_answers" to { a, b -> s(StyleContinuity.listAnswers(a, b)) + s(StyleContinuity.listAnswers(a, b, true)) },
  "playlist_matches" to { a, b -> val i = MusicRequestIntent.parse(b, 2026); s(i.styles.map { MusicRequestIntent.playlistMatches(a, it, i.christian) }) },
  "score" to { a, b -> val p = MusicRequestQuery.build(b); s(MusicRequestMatch.score(a, p, MusicRequestMoods.conceptGroupsFor(b, p))) },
  "same_artist" to { a, b -> s(MusicRequestArtist.sameName(a, b)) + s(SongResolver.artistMatches(a, b)) },
  "style_query" to { a, b -> val i = MusicRequestIntent.parse(a, 2026); s(i.styles.map { MusicRequestIntent.styleQuery(i, it, listOf(b)) }) },
  "excluded" to { a, b -> s(MusicRequestIntent.mentionsExcluded(MusicRequestIntent.parse(a, 2026), b)) },
  "names_only" to { a, b -> s(MusicStyle.namesOnly(a, MusicStyle.stylesIn(b))) },
)
fun song(i: Int, t: String, a: String) = SongItem("s$i", t, listOf(Artist(a, null)))
fun many(q: String, t: List<String>, a: List<String>, r: Random): List<Pair<String, String>> {
  val songs = t.indices.map { song(it, t[it], a[it]) }
  val out = ArrayList<Pair<String, String>>()
  out += "best_match" to s(Gen.bestSpecificMatch(q, songs)?.id)
  out += "exact_title" to s(Gen.exactTitleMatch(q, songs)?.id)
  out += "dominant" to s(Gen.dominantArtist(songs))
  out += "hit" to s(SongResolver.pickSearchHit(t, a.map { listOf(it) }, q, "")) + s(SongResolver.pickSearchHit(t, a.map { listOf(it) }, q, a[0]))
  out += "spaced" to s(MusicRequestRanking.spacedByArtist(songs) { it.artists[0].name }.map { it.id })
  MusicRequestKaraoke.parse("karaoke de $q")?.let { k ->
    val p = MusicRequestKaraoke.select(k, songs, 10) { MusicRequestKaraoke.Cand(it.title, null, it.artists.map { x -> x.name }) }
    out += "karaoke_select" to s(p.kind) + s(p.ordered.map { it.id }) + MusicRequestKaraoke.label(k, p.kind, p.best?.title)
  }
  out += "category" to s(MusicRequestMoods.pickCategory(t, q, MusicRequestQuery.build(q)))
  out += "ranked" to run { val p = MusicRequestQuery.build(q); s(MusicRequestMatch.rankedIndices(t, p, MusicRequestMoods.conceptGroupsFor(q, p))) }
  val i = MusicRequestIntent.parse(q, 2026)
  // knowledge derived from the inputs so the other side can rebuild it: genre of artist n = titles[n]
  val k = MusicRequestStyleGate.Knowledge(a.indices.filter { it % 3 == 0 }.associate { a[it].trim().lowercase() to t[it] }, a.indices.filter { it % 4 == 1 }.mapNotNull { n -> MusicStyle.fromText(t[n])?.let { a[n].trim().lowercase() to it } }.toMap(), emptyMap(), a.indices.associate { a[it].trim().lowercase() to (it * 40L) })
  val c = songs.map { MusicRequestStyleGate.Cand(it.id, it.title, null, it.artists.map { x -> x.name }) }
  val said = StyleContinuity.saidStyles(songs.map { it.title to it.artists.map { x -> x.name } }, i.styles)
  for (pop in listOf(emptySet<String>(), setOf("s2", "s3", "s4"))) {
    val o = MusicRequestStyleGate.judgeWithFallback(i, c, pop, setOf("s5"), k, 6, said)
    out += (if (pop.isEmpty()) "gate" else "gate_listed") to listOf(o.keptIds, o.match, o.unknown, o.off, o.unpopular, o.excluded, o.relaxed, o.confirmedIds.sorted()).joinToString(";") { s(it) }
  }
  return out
}
fun main(args: Array<String>) {
  val r = Random(7)
  val lits = File(args[0]).readLines().filter { it.isNotBlank() }
  val prompts = File(args[1]).readLines().filter { it.isNotBlank() }
  val extra = args[3].toInt(); val sample = args[4].toDouble()
  val out = File(args[2]).bufferedWriter()
  fun emit(f: String, input: List<String>, o: String) { if (r.nextDouble() < sample) out.write(f + US + input.joinToString(RS) + US + o.replace("\n", "\\n") + "\n") }
  for (t in lits + prompts) for ((n, f) in one) emit(n, listOf(t), f(t))
  val all = lits + prompts
  fun p() = if (r.nextInt(4) == 0) all[r.nextInt(all.size)] else prompts[r.nextInt(prompts.size)]
  repeat(extra) { val a = p(); val b = p(); for ((n, f) in two) emit(n, listOf(a, b), f(a, b)) }
  repeat(extra / 4) {
    val q = p(); val base = p()
    val t = (0 until 8).map { if (r.nextInt(3) == 0) q + listOf(" (Karaoke)", " (En Vivo)", " Remix", " - Karaoke Version", " (Instrumental)", "")[r.nextInt(6)] else if (r.nextInt(4) == 0) base + " (Karaoke Version)" else all[r.nextInt(all.size)] }
    val names = listOf("Karaoke Latino", "Juan Luis Guerra", "Marcos Witt", "Sing King", "Karol G", "Queen")
    val a = (0 until 8).map { if (r.nextInt(3) == 0) all[r.nextInt(all.size)] else names[r.nextInt(names.size)] }
    for ((n, o) in many(q, t, a, r)) emit(n, listOf(q) + t + a, o)
  }
  out.close()
}

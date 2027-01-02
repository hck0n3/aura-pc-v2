package iad1tya.echo.music.playback
// Questions for the smart queue: made up from a fixed seed, answered by Android's own code. Lists join with
// "|", the fields of one item with ",", nothing is "~". See crates/reco/tests/engine_parity.rs.
import android.content.Context
import android.content.SharedPreferences
import iad1tya.echo.music.db.entities.*
import iad1tya.echo.music.dislike.DislikeStore
import iad1tya.echo.music.reco.*
import iad1tya.echo.music.stats.StatsPlayRow
import java.io.File
import java.time.Instant
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.ZoneOffset
import java.util.Random
import kotlinx.coroutines.runBlocking

class Memory : SharedPreferences, SharedPreferences.Editor {
  override val all = LinkedHashMap<String, Any?>()
  override fun edit() = this
  override fun getString(a: String, b: String?) = all[a] as? String ?: b
  override fun getBoolean(a: String, b: Boolean) = all[a] as? Boolean ?: b
  override fun getInt(a: String, b: Int) = all[a] as? Int ?: b
  override fun getLong(a: String, b: Long) = all[a] as? Long ?: b
  override fun contains(a: String) = a in all
  override fun putString(a: String, b: String?) = apply { all[a] = b }
  override fun putBoolean(a: String, b: Boolean) = apply { all[a] = b }
  override fun putInt(a: String, b: Int) = apply { all[a] = b }
  override fun putLong(a: String, b: Long) = apply { all[a] = b }
  override fun remove(a: String) = apply { all.remove(a) }
  override fun clear() = apply { all.clear() }
  override fun apply() {}
  override fun commit() = true
}
class Phone : Context() {
  private val stores = HashMap<String, Memory>()
  override fun getSharedPreferences(a: String, b: Int): SharedPreferences = stores.getOrPut(a) { Memory() }
}

const val NOW = 1_790_000_000_000L
const val HOUR = 3_600_000L
val STYLES = listOf("salsa", "bachata", "cumbia", "worship", "reggaeton", "rock", "pop", "corridos", "balada", "trap")
val FAMILIES = listOf("latin", "urban", "rock", "pop")
val NAMES = listOf("Ana", "Beto", "Caro", "Dani", "Eva", "Fito", "Gala", "Hugo", " ANA ", "Marcos Witt", "Lilly Goodman")
val GENRES = listOf("Salsa y Tropical", "Christian & Gospel", "Rock", "Pop Latino", "Hip-Hop/Rap", "Música Mexicana", "Dance", "Worship", "Urbano latino", "Alternative")
val TITLES = listOf("Amor eterno", "Love me now", "Dios es bueno", "Holy is the Lord", "Noche de salsa", "Fuego (En Vivo)", "Baila bachata", "Heart of rock", "Mi corazón", "Jesús te ama", "Perreo", "One")
val LONG_TITLES = listOf("Por eso te quiero con el alma", "The night you were with me", "Amor de mi vida (feat. The Boys)", "Alabanza a mi Dios", "Você é o amor da minha vida")
val LANGS = listOf("es", "en", "pt", "x")

val TEMPOS = listOf(70.0, 84.5, 85.0, 90.0, 100.0, 101.0, 117.9, 118.0, 128.0, 128.0, 174.0)

fun t(x: Any?): String = when (x) {
  null -> "~"
  is Boolean -> if (x) "1" else "0"
  is Pair<*, *> -> t(x.first) + "," + t(x.second)
  is Collection<*> -> x.joinToString("|") { t(it) }
  is Array<*> -> x.joinToString(",") { t(it) }
  else -> x.toString()
}
fun sorted(x: Collection<String>?) = t(x.orEmpty().sorted())

class Asker(private val out: java.io.Writer, private val r: Random) {
  fun say(name: String, vararg input: Any?, answer: Any?) =
    out.write(name + "\u001f" + input.joinToString("\u001e") { t(it) } + "\u001f" + t(answer) + "\n")
  fun n(max: Int) = r.nextInt(max)
  fun yes(oneIn: Int = 2) = r.nextInt(oneIn) == 0
  fun <T> of(x: List<T>) = x[r.nextInt(x.size)]
  fun <T> maybe(x: List<T>, oneIn: Int = 3): T? = if (yes(oneIn)) null else of(x)
  fun <T> some(x: List<T>, max: Int) = (0 until n(max + 1)).map { of(x) }.toCollection(LinkedHashSet())
  fun said(): Boolean? = listOf(null, true, false)[n(3)]

  fun lanes() {
    val lane = ContextLane.Lane(maybe(listOf("es", "en")), yes(), yes(4), some(FAMILIES, 2), yes(), yes())
    val c = ContextLane.Candidate(of(StyleContinuity.Verdict.entries), ContextLane.LangEvidence(maybe(LANGS), yes()), maybe(FAMILIES), yes(), yes(4), yes(4))
    say("tier", lane.language, lane.mixed, lane.christian, lane.families, lane.stylesKnown, lane.familyFromSeed,
      c.verdict, c.language.code, c.language.strong, c.family, c.christian, c.genericUnknown, c.languageOnly, answer = ContextLane.tier(lane, c))
    val heard = (0 until n(9)).map { ContextLane.LangEvidence(maybe(listOf("es", "es", "es", "en", "x")), yes()) }
    val min = n(4)
    val l = ContextLane.contextLanguage(heard, min)
    say("context_language", heard.map { it.code to it.strong }, min, answer = arrayOf(l.code, l.mixed, l.weak))
    val near = maybe(listOf(1, 2, 3)) ?: 10
    val known = (0 until n(6)).map { maybe(STYLES.take(near)) }
    say("few_known", known, answer = sorted(ContextLane.fewKnownStyles(known)))
    val styles = some(STYLES, 1)
    val families = (0 until n(8)).map { maybe(FAMILIES) }
    say("family_hint", styles, families, answer = sorted(ContextLane.familyHint(styles, families)))
    val songs = (0 until n(12)).map { listOf(of(NAMES)) to maybe(FAMILIES.take(2)) }
    val circle = some(NAMES, 6).map { it.trim().lowercase() }.toSet()
    say("circle_families", songs.map { it.first[0] to it.second }, circle, answer = sorted(ContextLane.circleFamilies(songs, circle, 8, 3, 0.6)))
    val tiers = (0 until n(10)).map { maybe(listOf(0, 1, 2, 3, 4), 5) }
    val ids = tiers.indices.toList()
    val enough = n(8)
    say("cap_unproven", tiers, enough, answer = ContextLane.capUnproven(ids, { tiers[it] }, enough))
    val faith = tiers.map { yes() }
    say("choose", tiers, faith, enough, answer = ContextLane.choose(ids, tiers, faith, enough))
    val steps = tiers.map { it ?: 0 }
    val staying = n(4)
    say("weakest", steps, faith, staying, enough, answer = ContextLane.weakestToDrop(steps, faith, staying, enough).sorted())
    val start = tiers.map { yes(3) }
    val spare = (10 until 10 + n(4)).toList()
    val hold = yes()
    say("keep_style", tiers, start, spare, hold, answer = ContextLane.keepStyle(ids, { tiers.getOrNull(it) }, { start.getOrElse(it) { i -> i % 2 == 0 } }, spare, hold))
  }

  fun patterns() {
    val shares = some(STYLES, 5).associateWith { n(20) / 20.0 }
    val told = shares.map { it.key to it.value }
    say("pattern_shares", told, answer = ContextPattern.patternShares(shares))
    val length = n(12)
    say("seed_lanes", told, length, answer = ContextPattern.seedLanes(shares, length))
    val songs = (0 until n(14)).map { Triple(maybe(STYLES), yes(3), maybe(NAMES, 6)) }
    say("pattern", told, songs.map { arrayOf(it.first, it.second, it.third) },
      answer = ContextPattern.arrange(songs.indices.toList(), shares, { songs[it].first }, { songs[it].second }, { songs[it].third }))
    val seeds = (0 until 3).map { maybe(STYLES) }
    val pages = (0 until 3).map { (0 until n(6)).map { "s${n(9)}" } }
    say("inherited", seeds, pages[0], pages[1], pages[2], answer = ContextPattern.inheritedLanes(seeds, pages).toSortedMap().map { it.key to it.value })
    val singers = (0 until n(12)).map { of(NAMES) }
    val limit = n(6)
    say("study_artists", singers, limit, answer = ContextPattern.studyArtists(singers, limit))
    val spaced = (0 until n(14)).map { maybe(NAMES.take(6), 6)?.lowercase() }
    val lead = (0 until n(3)).map { of(NAMES) }
    say("space", spaced, lead, answer = ArtistSpacing.space(spaced.indices.toList(), { spaced[it] }, lead))
    val exempt = some(NAMES, 1).map { it.trim().lowercase() }.toSet()
    say("cap_artist", spaced, exempt, answer = ArtistSpacing.capPerArtist(spaced.indices.toList(), { spaced[it] }, exempt = exempt))
  }

  fun genres() = some(NAMES, 6).associate { it.trim().lowercase() to of(GENRES) }

  fun profiles() {
    val known = genres()
    val pool = (0 until n(12)).map { ContextProfile.Track(listOf(of(NAMES)) + some(NAMES, 1), of(TITLES)) }
    val artists = listOf(of(NAMES))
    val genre = maybe(GENRES.map { it.lowercase() } + listOf("worship"))
    val p = ContextProfile.build(pool, known)
    say("profile", known.map { it.key to it.value }, pool.map { (listOf(it.title) + it.artists).toTypedArray() }, artists, genre,
      answer = p?.let {
        arrayOf(it.active, it.knownArtists, it.languageHint != null, it.coverage, ContextProfile.steerTerm(it, artists, genre)) .toList() +
          it.genreShare.toSortedMap().flatMap { g -> listOf(g.key, g.value) } + it.artistSet.sorted()
      })
  }

  fun evidence() = ArtistFaith.FaithEvidence(said(), said(), said(), said(), null, if (yes(8)) said() else null)
  fun told(e: ArtistFaith.FaithEvidence) = arrayOf(e.itunesAlbums, e.itunesArtist, e.study, e.musicBrainz, e.user)

  fun faith() {
    val e = evidence()
    val genre = maybe(GENRES)
    say("faith_vote", told(e), genre, answer = listOf(ArtistFaith.vote(e), ArtistFaith.onlyHints(e), ArtistFaith.strongConflict(e), ArtistFaith.searchVouchRevoked(e, genre), ArtistFaith.fromGenre(genre)))
    val circle = (0 until n(9)).map { evidence() }
    say("faith_circle", circle.map { told(it) }, answer = ArtistFaith.ofCircle(circle))
    val albums = (0 until n(6)).map { SeedSongFaith.Album(of(TITLES), maybe(GENRES), maybe(listOf("1999-01-01", "2005-05-05", "2012-10-10", "2020-02-02"))) }
    val told = listOf(if (yes(6)) said() else null, said(), said())
    val hint = yes(); val past = yes()
    val title = of(TITLES); val album = maybe(TITLES)
    val other = of(TITLES); val otherAlbum = maybe(TITLES); val guests = (0 until n(3)).map { said() }
    val f = SeedSongFaith(told[0], told[1], told[2], hint, title, album, past, albums)
    say("seed_song_faith", told, hint, past, title, album, albums.map { arrayOf(it.title, it.genre, it.released) }, other, otherAlbum, guests,
      answer = arrayOf(f.queueChristian, f.fits(other, otherAlbum, guests)))
  }

  fun session() {
    val plays = (0 until n(10)).map { SessionStyle.Play("s${n(8)}", maybe(NAMES)?.trim()?.lowercase(), maybe(STYLES.take(4)), maybe(FAMILIES), !yes(3), !yes(3)) }
    val told = plays.map { arrayOf(it.id, it.artistKey, it.style, it.family, it.kept, it.chosen) }
    val styles = some(STYLES.take(4), 2)
    val families = some(FAMILIES, 1)
    val own = some(NAMES, 1).map { it.trim().lowercase() }.toSet()
    say("joined", told, styles, answer = sorted(SessionStyle.joined(plays, styles)))
    val seeds = SessionStyle.keptSeeds(plays, styles, families, own)
    say("kept_seeds", told, styles, families, own, answer = seeds)
    val used = (0 until n(6)).map { "s${n(8)}" }
    say("drift_seed", seeds, used, answer = SessionStyle.driftProofSeed("now", seeds, used))
    val queued = plays.map { SessionStyle.Queued(it.id, it.style, yes(4)) }
    say("off_style", queued.map { arrayOf(it.id, it.style, it.ownArtist) }, styles, answer = sorted(SessionStyle.offStyleQueued(queued, styles)))
    val run = (0 until n(4)).map { maybe(STYLES.take(2), 6) }
    say("skipped_style", run, styles, answer = SkipRunStyle.excluded(run, styles))
    val hour = n(24)
    say("hour_bucket", hour, answer = TimeOfDayTaste.bucketOf(hour))
    val songs = (0 until n(8)).map { maybe(STYLES.take(3)) to arrayOf(yes(), yes(4)) }
    say("artist_first", songs.map { arrayOf(it.first, it.second[0], it.second[1]) }, styles,
      answer = SeedArtistFirst.pick(songs.indices.toList(), styles, { songs[it].first }, { songs[it].second[0] }, { songs[it].second[1] }))
    val title = of(TITLES); val album = maybe(TITLES + listOf("Pistas", "Karaoke Hits"))
    say("backing", title, album, answer = SeedArtistFirst.isBackingTrack(title, album))
    say("style_named", title, album, styles, answer = SeedArtistFirst.styleNamed(title, album, styles))
  }

  fun moments() {
    val tracker = SessionMoment.Tracker()
    val burst = BrowseBurst.Tracker()
    var at = NOW
    val steps = (0 until 14).map { i ->
      at += if (yes(9)) HOUR else 200_000L
      val pace = maybe(listOf(SessionMoment.Pace.FAST, SessionMoment.Pace.CALM), 6)
      val heard = !yes(3); val hour = n(24); val speaker = yes()
      tracker.onSong(pace, heard, hour, speaker, at)
      val skip = !yes(3); val natural = !skip && yes(); val ms = of(listOf(0L, 3_000L, 9_999L, 10_000L, 29_999L, 30_000L, 200_000L)); val neutral = yes(6)
      val before = burst.streakBefore("s$i")
      val kind = burst.onEnded("s$i", skip, natural, ms, neutral)
      arrayOf(pace, heard, hour, speaker, at) to (tracker.moment to (arrayOf(skip, natural, ms, neutral) to arrayOf(kind, before)))
    }
    say("moment", steps.map { it.first }, answer = steps.map { it.second.first })
    say("burst", steps.map { it.second.second.first }, answer = steps.map { it.second.second.second })
    val classes = (0 until n(10)).map { listOf(null, DjGenreTable.GenreClass.SOFT, DjGenreTable.GenreClass.ENERGETIC)[n(3)] }
    val singers = classes.map { maybe(NAMES.take(5), 6)?.lowercase() }
    val lead = (0 until n(3)).map { of(NAMES) }
    val night = yes()
    say("energy", classes.indices.map { arrayOf(classes[it]?.let { c -> if (c == DjGenreTable.GenreClass.SOFT) "CALM" else "FAST" }, singers[it]) }, lead, night,
      answer = QueueEnergy.arrange(classes.indices.toList(), { QueueEnergy.classStep(classes[it]) }, { singers[it] }, lead, null, night).items)
    val slots = (0 until n(10)).map { TailRerank.Slot(3 + it, !yes(4), yes(5), yes(6), (n(400) - 200) / 20.0) }
    val size = 3 + slots.size + n(3); val reorder = !yes(4)
    say("tail", size, slots.map { arrayOf(it.index, it.smart, it.fixed, it.drop, it.shift) }, reorder,
      answer = TailRerank.plan(size, slots, reorder)?.let { arrayOf(it.reordered, it.dropped).toList() + it.target.toList() })
    val tastes = (0 until 2).map { if (yes(8)) null else (n(60) - 30) / 10.0 }
    val co = (0 until 2).map { n(6) }
    say("pull_delta", tastes, co, answer = TailRerank.pullDelta(tastes[0], tastes[1], co[0], co[1]))
  }

  fun chosen() {
    val tracker = SessionMoment.Tracker()
    var at = NOW
    val steps = (0 until 14).map {
      at += if (yes(9)) HOUR else 200_000L
      val genre = maybe(listOf(DjGenreTable.GenreClass.SOFT, DjGenreTable.GenreClass.ENERGETIC), 2)
      val tempo = maybe(TEMPOS, 4); val heard = !yes(3); val hour = n(24); val speaker = yes()
      val pick = if (yes(6)) of(listOf("NONE") + SessionMoment.Moment.entries.map { m -> m.name }) else null
      if (pick != null) tracker.choose(SessionMoment.Moment.entries.firstOrNull { m -> m.name == pick }, at)
      else tracker.onSong(SessionMoment.paceOf(genre, tempo), heard, hour, speaker, at)
      arrayOf(genre?.let { g -> if (g == DjGenreTable.GenreClass.SOFT) "CALM" else "FAST" }, tempo, heard, hour, speaker, at, pick) to
        arrayOf(tracker.moment, tracker.moment?.let { m -> SessionMoment.fit(m, tempo, genre) })
    }
    say("chosen_moment", steps.map { it.first }, answer = steps.map { it.second })
    val readings = listOf(-1.0, 0.0, 90.0, 92.0, 128.0, 131.0, 180.0)
    val (a, z) = of(readings) to of(readings)
    say("tempo_of", a, z, answer = QueueEnergy.tempoOf(a, z))
    val measured = (0 until n(12)).map { maybe(NAMES.take(5), 6) to of(TEMPOS) }
    say("artist_tempos", measured, answer = QueueEnergy.artistTempos(measured).toSortedMap().map { it.key to it.value })
    val songs = (0 until n(10)).map { Triple(maybe(TEMPOS, 4), maybe(NAMES.take(5), 6)?.lowercase(), yes(4)) }
    val lead = (0 until n(3)).map { of(NAMES) }
    val before = maybe(TEMPOS); val night = yes()
    say("tempos", songs.map { arrayOf(it.first, it.second, it.third) }, lead, before, night,
      answer = QueueEnergy.arrange(songs.indices.toList(), { songs[it].first }, { songs[it].second }, lead, before, night, { songs[it].third }).items)
  }

  fun steering() {
    val said = when (n(4)) { 0 -> null; 1 -> StyleContinuity.Override.Similar; 2 -> StyleContinuity.Override.AnyStyle; else -> StyleContinuity.Override.Exact(of(STYLES)) }
    val styles = some(STYLES, 3)
    say("override", styles, when (said) { null -> null; is StyleContinuity.Override.Exact -> said.style; else -> if (said == StyleContinuity.Override.Similar) "SIMILAR" else "ANY" },
      answer = sorted(StyleContinuity.applyOverride(StyleContinuity.Target(styles.ifEmpty { null }, null, false), said).styles))
    val extra = some(STYLES, 2) + some(setOf("new:zouk", "new:ñandú", "new:latin jazz").toList(), 2)
    say("picker", extra, answer = MusicStyle.pickerOrder(extra))
    val f = (0 until 4).map { yes() }
    say("fence", f, answer = StyleContinuity.fenceOf(f[0], f[1], f[2], f[3]))
    val kind = of(listOf("MOOD", "ARTIST", "MIX"))
    val title = of(TITLES + NAMES + GENRES + listOf("", " ", "Entrenamiento", "Workout", "Relajación", "Dembow mix", "Salsa romántica"))
    val language = maybe(LANGS)
    val s = steerSearchFor(kind == "MOOD", title, AutoplayChip.Kind.entries.firstOrNull { it.name == kind }, title, null, language)
    say("steer", kind, title, language, answer = arrayOf(s.query, s.provesFaith))
  }

  /** Pulses with noise, made the same way on both sides: only how to make them is written down. */
  fun beats() {
    val hops = of(listOf(1_100, 1_500, 3_000)); val period = 330 + n(560); val noise = n(40); val seed = n(1_000_000)
    var x = seed.toLong()
    val bass = FloatArray(hops) { i ->
      x = (x * 1_103_515_245L + 12_345L) and 0x7fffffffL
      val since = i * 10 % period
      (-70.0 + maxOf(0, 200 - since) / 4.0 + (x shr 16) % (noise + 1)).toFloat()
    }
    say("beats", hops, period, noise, seed, answer = iad1tya.echo.music.playback.audio.DjBeatAnalysis.analyse(bass, hopMs = 10.0)?.bpm)
  }

  fun model() {
    var s = QueueModel.empty()
    var losses = emptyList<Pair<Double, Double>>()
    val steps = (0 until 30 + n(60)).map {
      val x = QueueModel.features(QueueModel.Feature.entries.filter { yes(3) }.associateWith { (n(30) - 15) / 10.0 })
      val heard = if (yes(3)) yes() else x[1] > 0
      val weight = of(listOf(1.0, 1.0, 0.5, 2.0))
      val judged = !yes(8)
      if (judged) losses = QueueModel.checked(losses, QueueModel.predictions(s, x), heard)
      s = QueueModel.trained(s, x, heard, weight)
      arrayOf(heard, weight, judged) to x.toTypedArray()
    }
    val s2 = s.copy(trusted = QueueModel.checkOf(losses).trusted)
    val ask = QueueModel.features(QueueModel.Feature.entries.associateWith { (n(20) - 10) / 10.0 })
    say("model", steps.map { it.first.toList() .plus(it.second).toTypedArray() }, ask.toTypedArray(),
      answer = listOf(s2.trusted, QueueModel.predict(s2, ask), QueueModel.ranks(s2, ask)))
  }

  fun memories() {
    val phone = Phone()
    val genres = genres()
    val steps = (0 until 40).map {
      val a = of(NAMES); val b = of(NAMES); val x = "s${n(4)}"; val y = "s${n(4)}"; val full = !yes(3); val now = NOW - n(200) * 24 * HOUR
      arrayOf(x, a, y, b, full, now)
    }.sortedBy { it[5] as Long }
    for (s in steps) {
      SongChainMemory.record(phone, s[0] as String, s[1] as String, s[2] as String, s[3] as String, "UC" + (s[3] as String).trim().lowercase(), s[5] as Long)
      RouteTaste.record(phone, RouteTaste.Route.SPEAKER, s[3] as String, s[4] as Boolean, s[5] as Long)
    }
    RouteTaste.current = RouteTaste.Route.SPEAKER
    val bias = RouteTaste.biasNow(phone, genres)
    val learned = SongChainMemory.learnedAfter(phone, "s1", "Ana", NOW)
    val asks = (0 until 6).map { arrayOf("s${n(4)}", of(NAMES), of(TITLES)) }
    say("memories", steps, genres.map { it.key to it.value }, asks, answer = listOf(
      learned.songs.sorted().joinToString(";"), learned.artists.sorted().joinToString(";")) + asks.map {
        arrayOf(SongChainMemory.ranks(learned, it[0], listOf(it[1])), bias?.lean(it[1], it[2], null) ?: 0.0) })
  }

  fun map() {
    var at = NOW
    val plays = (0 until 260).map { at += if (yes(12)) 3 * HOUR else 200_000L; SongMap.Play("s${if (yes()) n(35) else 35 + n(35)}", at, 180_000) }
    val skips = (0 until 40).map { SongMap.Skip("s${n(80)}", NOW + n(300) * 200_000L) }
    val by = (0 until 80).associate { "s$it" to "singer ${it % 9}" }
    val v = SongMap.train(plays, skips, by)
    val last = (0 until 3).map { "s${n(70)}" to "singer ${n(9)}" }
    val here = SongMap.here(v, last)
    val asks = (0 until 12).map { "s${n(90)}" to of(listOf(null, "Singer 3", "nobody")) }
    say("song_map", plays.map { arrayOf(it.songId, it.endMs, it.playMs) }, skips.map { it.songId to it.atMs }, last, asks,
      answer = asks.map { here?.homeLift(it.first, it.second) ?: 0.0 })
  }

  fun time(ms: Long): LocalDateTime = LocalDateTime.ofInstant(Instant.ofEpochMilli(ms), ZoneOffset.UTC)

  fun taste() {
    val singers = NAMES.map { ArtistEntity("UC" + it.trim().lowercase(), it.trim()) }.distinctBy { it.id } + ArtistEntity("UC2", "Ana")
    val catalogue = (0 until 14).map { i ->
      Song(SongEntity("s$i", of(TITLES), listOf(0, 180, 240)[n(3)], yes(4), if (yes()) "al${n(5)}" else null, if (yes()) time(NOW - n(100) * 24 * HOUR) else null),
        listOf(of(singers)) + (if (yes(4)) listOf(of(singers)) else emptyList()))
    }
    fun song(s: Song) = arrayOf(s.song.id, s.song.title, s.song.duration, s.song.liked, s.song.albumId, s.song.inLibrary?.toInstant(ZoneOffset.UTC)?.toEpochMilli(),
      s.artists.joinToString(";") { it.id + ":" + it.name })
    fun ids(max: Int) = some(catalogue.map { it.song.id }, max)
    fun who(max: Int) = some(singers, max).map { it.id }.toSet()
    val events = (0 until n(40)).map { EventWithSong(Event(time(NOW - n(90 * 24) * HOUR), n(260_000).toLong()), of(catalogue)) }
    val hidden = DislikeStore.Disliked(ids(1), who(1), some(listOf("al0", "al1"), 1), emptySet(), ids(1), who(1))
    val quick = (0 until n(10)).map { val a = of(singers); QuickSkipLog.Entry("s${n(14)}", if (yes(5)) null else a.id, a.name, NOW - n(60 * 24) * HOUR, n(60_000).toLong(), 180_000) }
    val soft = (0 until n(10)).map { val a = of(singers); SoftLikeLog.Entry("s${n(14)}", if (yes(5)) null else a.id, a.name, NOW - n(60 * 24) * HOUR, SoftLikeLog.Source.SHARE) }
    val followed = some(singers, 2).map { it.copy(followedByUserAt = if (yes()) time(NOW - 24 * HOUR * n(50)) else null) }
    val edits = ArtistTasteEdits.Edits(
      some(singers, 1).map { ArtistTasteEdits.Entry(if (yes()) null else it.id, it.name, NOW) },
      some(singers, 1).map { ArtistTasteEdits.Entry(if (yes()) null else it.id, it.name, NOW - n(40) * 24 * HOUR) })
    val genres = genres()
    val gone = catalogue.filter { it.song.id in hidden.songs }
    val p = runBlocking {
      AffinityEngine.buildProfile(events, hidden, NOW, genres, emptyList(), catalogue.take(8), followed, emptyMap(), quick, gone, soft, edits)
    }
    fun entry(e: ArtistTasteEdits.Entry) = arrayOf(e.id, e.name, e.atMs)
    say("taste", catalogue.map { song(it) }, events.map { arrayOf(it.song.song.id, it.event.timestamp.toInstant(ZoneOffset.UTC).toEpochMilli(), it.event.playTime) },
      hidden.songs, hidden.artists, hidden.albums, hidden.softSongs, hidden.softArtists,
      quick.map { arrayOf(it.songId, it.artistId, it.artistName, it.atMs, it.listenedMs, it.durationMs) },
      soft.map { arrayOf(it.songId, it.artistId, it.artistName, it.atMs) },
      followed.map { arrayOf(it.id, it.name, it.followedByUserAt?.toInstant(ZoneOffset.UTC)?.toEpochMilli()) },
      edits.pins.map { entry(it) }, edits.forgotten.map { entry(it) }, genres.map { it.key to it.value },
      answer = catalogue.map { p.score(it) } + catalogue.map { p.scoreNames(it.artists.map { a -> a.name }, it.song.title) } +
        NAMES.map { p.artistWeight(it) } + catalogue.map { p.softPenalty(it.song.id, it.artists.map { a -> a.id }, it.artists.map { a -> a.name }) })
  }

  // --- Home, the lists Aura makes by itself, the radio of an artist and the search ---------------------------

  fun seasons() {
    val day = LocalDate.of(2024 + n(12), 1, 1).plusDays(n(366).toLong()); val southern = yes(3)
    val season = SeasonalShelf.seasonOf(day, southern)
    val total = n(12).toLong(); val christian = if (total == 0L) 0L else n(total.toInt() + 1).toLong()
    val taste = SeasonalShelf.tasteOf(christian, total); val spanish = yes()
    say("season", day.toEpochDay(), southern, christian, total, spanish,
      answer = listOf<Any>(season.name.lowercase()) + SeasonalShelf.queries(season, taste, spanish))
    val (aFrom, aTo) = TimeCapsule.oneYearAgo(day); val (bFrom, bTo) = TimeCapsule.lastYear(day)
    say("capsule", day.toEpochDay(), answer = listOf(aFrom, aTo, bFrom, bTo).map { it.toInstant(ZoneOffset.UTC).toEpochMilli() })
  }

  fun entry() = SuggestionFit.Entry(of(TITLES + LONG_TITLES), listOf(of(NAMES)) + (if (yes(5)) listOf(of(NAMES)) else emptyList()), maybe(TITLES, 2))
  fun told(e: SuggestionFit.Entry) = arrayOf(e.title, e.artists.joinToString(";"), e.album)
  fun <T> known(value: () -> T) = some(NAMES, 4).associate { it.trim().lowercase() to value() }
  fun fits() {
    val genres = genres()
    val styles = known { of(STYLES) }; val languages = known { of(LANGS.take(3)) }; val tags = known { of(STYLES) }
    val studied = known { yes() }; val brainz = known { yes() }
    val knowledge = SuggestionFit.Knowledge(
      styles = styles.mapValues { mapOf(it.value to 3) }, languages = languages.mapValues { mapOf(it.value to 3) }, musicBrainzStyles = tags,
      seedChristian = studied.filterValues { it }, seedSecular = studied.filterValues { !it }.mapValues { true }, musicBrainzFaith = brainz)
    val list = (0 until n(14)).map { entry() }
    val kind = n(3); val name = maybe(listOf("Salsa vieja", "Para orar", "Ana y más", "Rock en español")); val seed = entry()
    val taste = SuggestionFit.profileOf(list, genres, knowledge = knowledge, styleShare = SuggestionFit.TASTE_STYLE_SHARE, taste = true)
    var p = when (kind) {
      0 -> taste
      1 -> SuggestionFit.profileOf(list, genres, name, knowledge)
      else -> SuggestionFit.seedOrTaste(SuggestionFit.seedProfile(seed, genres, knowledge), taste)
    }
    val cut = n(4)
    if (cut == 1) p = SuggestionFit.withoutLanguage(p)
    if (cut == 2) p = SuggestionFit.faithOnly(p)
    val asks = (0 until 12).map { entry() }
    say("fit", genres.map { it.key to it.value }, styles.map { it.key to it.value }, languages.map { it.key to it.value }, tags.map { it.key to it.value },
      studied.map { it.key to it.value }, brainz.map { it.key to it.value }, list.map { told(it) }, kind, name, listOf(told(seed)), cut, asks.map { told(it) },
      answer = listOf(sorted(p.target.styles).replace("|", ";"), p.target.language, p.target.christian, p.secular, sorted(p.languages).replace("|", ";")) +
        asks.map { SuggestionFit.verdictOf(p, it) to SuggestionFit.surelyFits(p, it) })
  }

  fun mixes() {
    val plays = (0 until n(60)).map { StatsPlayRow("s${n(12)}", NOW - n(28 * 24) * HOUR + it, 1) }
    val hour = TimeOfDayTaste.hourOfStored(NOW)
    say("day_mix", plays.map { it.songId to it.timestamp },
      answer = arrayOf(DayMixName.slotIds(plays, DayMixName.dayOfStored(NOW), DayMixName.partOf(hour)).joinToString(";"),
        TimeOfDayTaste.topIds(plays, TimeOfDayTaste.bucketOf(hour)).joinToString(";")))
    val a = of(TEMPOS + 0.0); val b = of(TEMPOS + 0.0)
    say("slow", a, b, answer = DayMixName.isSlow(a, b))
    val songs = (0 until n(40)).map { WeeklyDiscoveryPlan.Candidate("s${n(50)}", of(TITLES) + " " + n(4), listOf(of(NAMES)), listOf(null), null) }
    val ids = some((0 until 50).map { "s$it" }, 8); val keys = songs.take(3).map { WeeklyDiscoveryPlan.songKey(it) }.toSet(); val artists = some(NAMES, 4)
    fun row(c: WeeklyDiscoveryPlan.Candidate) = arrayOf(c.id, c.title, c.artistNames[0])
    say("weekly", songs.map { row(it) }, ids, artists,
      answer = WeeklyDiscoveryPlan.plan(songs, ids, keys, { it in artists }, { false }).map { it.id })
    val limit = n(25); val chosen = songs.take(n(4))
    say("fill", songs.map { row(it) }, chosen.size, limit,
      answer = DailyListPlan.fill(chosen, songs, limit, { WeeklyDiscoveryPlan.songKey(it) }, { NoRepeatKey.normalizeArtist(it.artistNames[0]).ifEmpty { "#" + it.id } }).map { it.id })
  }

  fun search() {
    val words = NAMES + TITLES + listOf("musica para dormir", "Música  para orar", "salsa", "ana y beto", "Ñandú", "¿?", "भक्ति गीत")
    var entries = emptyList<SearchMemory.Entry>()
    val steps = (0 until n(30)).map { arrayOf<Any?>(yes(), of(words), maybe(listOf("UC1", "UC2")), NOW - n(400) * 24 * HOUR) }.sortedBy { it[3] as Long }
    for ((artist, text, id, at) in steps) {
      text as String; at as Long
      val key = LiveSearchRules.key(text)
      if (key.isEmpty()) continue
      val same = entries.filter { it.artist == artist && it.key == key }
      val old = if (artist == false) same.firstOrNull() else if (id == null) same.maxByOrNull { it.scoreAt(at) } else same.firstOrNull { it.id == id } ?: same.firstOrNull { it.id == null }
      val score = (old?.scoreAt(at) ?: 0.0) + 1.0
      entries = entries.filter { it != old } + SearchMemory.Entry(artist as Boolean, key, LiveSearchRules.clean(text), if (artist) id as String? ?: old?.id else null, null, score, at)
    }
    val query = of(words).let { it.take(1 + n(it.length)) }
    val remote = some(words, 5).toList()
    val learned = SearchMemory.Learned(entries, NOW)
    say("search", steps, query, remote, answer = listOf(LiveSearchRules.key(query)) + SearchMemory.suggestions(query, remote, learned))
  }
}

fun main(args: Array<String>) {
  val rounds = args[1].toInt()
  File(args[0]).bufferedWriter().use { out ->
    val ask = Asker(out, Random(11))
    repeat(rounds) {
      ask.lanes(); ask.patterns(); ask.profiles(); ask.faith(); ask.session(); ask.moments(); ask.chosen(); ask.steering()
      if (it % 4 == 0) { ask.model(); ask.memories(); ask.taste() }
      if (it % 20 == 0) ask.map()
      if (it % 8 == 0) ask.beats()
    }
    repeat(rounds) { repeat(3) { ask.seasons(); ask.fits(); ask.search() }; ask.mixes() }
  }
}

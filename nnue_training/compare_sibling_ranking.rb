#!/usr/bin/env ruby
# Fixed comparison protocol: ten epochs, validation-only selection, untouched final test.
require 'json'
require 'digest'
require 'fileutils'
require 'shellwords'
require 'open3'

abort 'usage: ruby nnue_training/compare_sibling_ranking.rb GROUPS.jsonl NEW_RESULT_DIR [cost|classification]' unless (2..3).cover?(ARGV.length) && (ARGV[2].nil? || %w[cost classification].include?(ARGV[2]))
input, output, mode = ARGV
cost_ranking = mode == 'cost'
classification_only = mode == 'classification'
abort "already exists: #{output}" if File.exist?(output)
FileUtils.mkdir_p(output)
$stdout.sync = true
seed = classification_only ? 'both-roles-classification-v1' : cost_ranking ? 'cost-ranking-parents-v1' : 'sibling-ranking-parents-v2'
groups = File.foreach(input).map { |l| JSON.parse(l) }
cost_candidates = lambda do |children, child_role|
  label = child_role == 'defender' ? 1 : 0
  decisive = children.select { |c| c['label'] == label }
  decisive.sort_by! { |c| [c.fetch('search_positions'), c.fetch('id')] }
  next nil if decisive.length < 2
  cheap, expensive = decisive.first, decisive.last
  next nil if cheap['search_positions'] <= 0 || expensive['search_positions'] < 2*cheap['search_positions']
  child_role == 'defender' ? [cheap,expensive] : [expensive,cheap]
end
eligible = lambda do |g|
  cost_ranking ? !cost_candidates.call(g['children'], g['role'] == 'attacker' ? 'defender' : 'attacker').nil? : g['children'].map { |c| c['label'] }.compact.uniq.length == 2
end
# Union source families AND canonical positions (including unresolved children).
parents = Array.new(groups.length) { |i| i }
find = lambda do |i|
  parents[i] = parents[parents[i]] while parents[i] != parents[parents[i]]
  parents[i]
end
owners = {}
groups.each_with_index do |g, i|
  keys = ["source:#{g.fetch('source_id')}"] + ([g] + g.fetch('children')).map { |c| "features:#{c.fetch('features').join(',')}" }
  keys.each do |key|
    if owners.key?(key)
      a, b = find.call(i), find.call(owners[key])
      parents[[a,b].max] = [a,b].min
    else
      owners[key] = i
    end
  end
end
components = groups.each_index.group_by { |i| find.call(i) }
parts = { 'train' => [], 'validation' => [], 'test' => [] }
components.each_value do |indices|
  identity = indices.map { |i| groups[i].fetch('source_id') }.min
  bucket = Digest::SHA384.hexdigest("#{seed}:#{identity}").to_i(16) % 10
  part = bucket < 6 ? 'train' : (bucket < 8 ? 'validation' : 'test')
  indices.each { |i| parts[part] << groups[i] }
end
write_json = ->(path, object) { File.write(path, JSON.pretty_generate(object) + "\n") }
write_lines = ->(path, rows) { File.write(path, rows.map { |r| JSON.generate(r) }.join("\n") + "\n") }
sha = ->(path) { Digest::SHA384.file(path).hexdigest }
audit = { 'components' => components.length, 'largest_component' => components.values.map(&:length).max, 'split' => {}, 'overlaps' => {} }
parts.each do |name, gs|
  audit['split'][name] = { 'parents' => gs.length, 'mixed_parents' => gs.count { |g| g['children'].map { |c| c['label'] }.compact.uniq.length == 2 }, 'ranking_parents' => gs.count { |g| eligible.call(g) } }
end
parts.keys.combination(2) do |a,b|
  %w[source features].each do |kind|
    keys = lambda do |gs|
      kind == 'source' ? gs.map { |g| g['source_id'] }.uniq : gs.flat_map { |g| ([g]+g['children']).map { |c| c['features'] } }.uniq
    end
    overlap = (keys.call(parts[a]) & keys.call(parts[b])).length
    abort "split overlap #{a}/#{b}/#{kind}" unless overlap.zero?
    audit['overlaps']["#{a}/#{b}/#{kind}"] = overlap
  end
end
rows = {}
parts.each do |name, gs|
  # Keep ranking-eligible groups first; preserve complete siblings within the cap.
  ordered = gs.sort_by { |g| [eligible.call(g) ? 0 : 1, Digest::SHA384.hexdigest("#{seed}:#{g['id']}")] }
  rows[name] = []
  role_counts = Hash.new(0)
  ordered.each do |g|
    cs = g['children'].reject { |c| c['label'].nil? }
    next if cs.empty?
    role = cs.first.fetch('role')
    next if !classification_only && name == 'train' && role_counts[role] + cs.length > 5000
    rows[name].concat(cs)
    role_counts[role] += cs.length
  end
  if classification_only
    # Balance resolved positions, after splitting whole source/canonical families.
    rows[name].group_by { |r| r.fetch('features') }.each_value do |duplicates|
      abort "conflicting canonical labels in #{name}" if duplicates.map { |r| r['label'] }.uniq.length > 1
    end
    rows[name].uniq! { |r| r.fetch('features') }
    cells = rows[name].group_by { |r| "#{r['role']}/#{r['label']}" }
    quota = name == 'train' ? 2500 : 1000
    rows[name] = %w[attacker/0 attacker/1 defender/0 defender/1].flat_map do |cell|
      available = cells.fetch(cell, [])
      abort "#{name}: need #{quota} examples for #{cell}, got #{available.length}" if available.length < quota
      available.sort_by { |r| Digest::SHA384.hexdigest("#{seed}:example:#{r['id']}") }.first(quota)
    end
  end
  abort "empty #{name}" if rows[name].empty?
  role_labels = rows[name].group_by { |r| "#{r['role']}/#{r['label']}" }.transform_values(&:length)
  audit['split'][name]['role_labels'] = role_labels
  missing = %w[attacker/0 attacker/1 defender/0 defender/1].reject { |key| role_labels.fetch(key,0).positive? }
  abort "#{name} lacks #{missing.join(', ')}; provide both parent roles with resolved positive/negative children before comparing full search" unless missing.empty?
  write_lines.call("#{output}/#{name}.jsonl", rows[name])
  # Measure ordering at eligible parents (outcome contrast or decisive cost contrast).
  # Every selected attacker parent is proven mate by at least one resolved child.
  included_parents = rows[name].map { |c| c['parent_id'] }.uniq
  candidates = gs.select do |g|
    known_mate = classification_only || cost_ranking ? eligible.call(g) : g['children'].any? { |c| c['label'] == 1 }
    ((classification_only && name != 'train') || included_parents.include?(g['id'])) && g['role'] == 'attacker' && known_mate
  end
  candidates.sort_by! { |g| Digest::SHA384.hexdigest("#{seed}:search:#{g['id']}") }
  abort "need at least 32 eligible attacker parents in #{name}; generate more groups" if candidates.length < 32
  if classification_only
    search = candidates.first(32).map { |g| { id: g['id'], sfen: g['sfen'], expected: 'mate' } }
  else
    # Known non-mates require all legal children, not only the sampled candidates.
    nonmates = gs.select do |g|
      g['role'] == 'attacker' && g['children'].length == g['total_moves'] && g['children'].all? { |c| c['label'] == 0 }
    end.sort_by { |g| Digest::SHA384.hexdigest("#{seed}:search:#{g['id']}") }
    quota = name == 'test' ? 64 : 16
    abort "need #{quota} mate/nonmate parents in #{name}" if candidates.length < quota || nonmates.length < quota
    search = candidates.first(quota).map { |g| { id: g['id'], sfen: g['sfen'], expected: 'mate' } } +
             nonmates.first(quota).map { |g| { id: g['id'], sfen: g['sfen'], expected: 'nomate' } }
  end
  write_lines.call("#{output}/#{name}-search.jsonl", search)
  audit['split'][name].merge!('examples' => rows[name].length, 'labels' => rows[name].group_by { |c| c['label'] }.transform_values(&:length), 'search_examples' => search.length)
end
write_json.call("#{output}/split-audit.json", audit)
FileUtils.mkdir_p("#{output}/bin")
%w[learn init score benchmark_harness].each { |n| FileUtils.cp("target/release/#{n}", "#{output}/bin/#{n}") }
manifest = { seed: seed, epochs: 10, learning_rate: 0.01, selection: 'validation DF-PN errors, limits, total nodes, exported weighted BCE, epoch (ascending)', repeats: 3, training_cap: 10_000, training_cap_per_role: 5000, rank_weight: 1, ranking_mode: cost_ranking ? 'cost' : 'outcome', search_population: cost_ranking ? '32 attacker parents with two proven mates and at least 2x child cost difference; all mate' : '32 mixed-label attacker parents per split; all mate; not a non-mate benchmark', input_sha384: sha.call(input), binaries: {}, data: {}, source: {} }
%w[learn init score benchmark_harness].each { |n| manifest[:binaries][n] = sha.call("#{output}/bin/#{n}") }
Dir["#{output}/*.jsonl"].each { |p| manifest[:data][File.basename(p)] = sha.call(p) }
%w[nnue_training/src/bin/learn.rs nnue_training/src/bin/prepare_siblings.rs nnue_training/compare_sibling_ranking.rb].each { |p| manifest[:source][p] = sha.call(p) }
if classification_only
  manifest.merge!(selection: 'mean exported weighted BCE across roles on validation; epoch ascending', ranking_mode: 'disabled', balanced_cells: true,
                  search_population: '32 mixed-label attacker parents per split; all mate')
end
unless classification_only
  manifest.merge!(selection: 'validation errors, limits, worst node ratio against initialization across DF-PN/eval, sum of ratios, epoch',
                  search_population: 'train/validation: 16 proven mate + 16 proven nonmate attacker parents; test: 64+64')
end
write_json.call("#{output}/manifest.json", manifest)
FileUtils.cp(__FILE__, "#{output}/protocol.rb")
commands = File.open("#{output}/commands.sh", 'w')
commands.puts('#!/bin/sh', 'set -eu', '# Run from the repository root; outputs already present are protected by the learner.')
run = lambda do |args, path|
  commands.puts("#{args.shelljoin} > #{path.shellescape} 2> #{(path+'.stderr').shellescape}")
  commands.flush
  start = Process.clock_gettime(Process::CLOCK_MONOTONIC)
  success = system(*args, out: path, err: path+'.stderr')
  abort "command failed: #{args.shelljoin}; see #{path}.stderr" unless success
  Process.clock_gettime(Process::CLOCK_MONOTONIC)-start
end
score = lambda do |model, part, dest|
  run.call(["#{output}/bin/score", '--model', model, '--examples', "#{output}/#{part}.jsonl", '--output-file', dest], dest+'.log')
  scored = File.foreach(dest).map { |l| JSON.parse(l) }
  scale = File.foreach(model).find { |l| l.start_with?('logit_scale ') }.split.last.to_f
  loss = scored.sum do |r|
    z, y = r['score']/scale, r['label']
    (y == 1 ? 2 : 1) * ([z,0].max - y*z + Math.log(1+Math.exp(-z.abs)))
  end / scored.length
  by_id = scored.to_h { |r| [r['id'],r] }
  pairs = rows[part].group_by { |r| r['parent_id'] }.values.filter_map do |siblings|
    if cost_ranking
      pair = cost_candidates.call(siblings,siblings.first['role'])
      next if pair.nil?
      positive, negative = [[pair[0]], [pair[1]]]
    else
      positive, negative = siblings.partition { |r| r['label'] == 1 }
    end
    next if positive.empty? || negative.empty?
    differences = positive.product(negative).map { |p,n| (by_id.fetch(p['id'])['score']-by_id.fetch(n['id'])['score'])/scale }
    { 'loss' => differences.sum { |d| [-d,0].max + Math.log(1+Math.exp(-d.abs)) }/differences.length,
      'accuracy' => differences.sum { |d| d.positive? ? 1.0 : (d.zero? ? 0.5 : 0.0) }/differences.length }
  end
  per_role = scored.group_by { |r| r['role'] }.transform_values do |rs|
    role_loss = rs.sum do |r|
      z,y = r['score']/scale,r['label']
      (y == 1 ? 2 : 1)*([z,0].max-y*z+Math.log(1+Math.exp(-z.abs)))
    end / rs.length
    { 'count' => rs.length, 'loss' => role_loss, 'accuracy' => rs.count { |r| (r['score'] > 0) == (r['label'] == 1) }.to_f/rs.length }
  end
  { 'per_role' => per_role, 'loss' => loss, 'accuracy' => scored.count { |r| (r['score'] > 0) == (r['label'] == 1) }.to_f/scored.length,
    'pair_groups' => pairs.length, 'pair_loss' => pairs.empty? ? nil : pairs.sum { |p| p['loss'] }/pairs.length,
    'pair_accuracy' => pairs.empty? ? nil : pairs.sum { |p| p['accuracy'] }/pairs.length }
end
bench = lambda do |model, part, dest|
  run.call(["#{output}/bin/benchmark_harness", 'run', '--move-ordering=nnue-model', "--nnue-model=#{model}", '--max-positions=20000', "#{output}/#{part}-search.jsonl"], dest)
  records = File.foreach(dest).map { |l| JSON.parse(l) }
  abort "benchmark error: #{dest}" if records.any? { |r| r['type'] == 'error' }
  %w[df_pn eval].to_h do |e|
    rs = records.select { |r| r['type'] == 'result' && r['evaluator'] == e }
    expected = File.foreach("#{output}/#{part}-search.jsonl").count
    abort "incomplete benchmark: #{dest}" unless rs.length == expected
    [e, { 'count' => rs.length, 'correct' => rs.count { |r| r['correct'] }, 'limits' => rs.count { |r| r['limit_reached'] }, 'nodes' => rs.sum { |r| r['positions_inspected'] }, 'ms' => rs.sum { |r| r['elapsed_ms'] } }]
  end
end
run.call(["#{output}/bin/init", '--output', "#{output}/initial.nnue"], "#{output}/init.log")
metrics = {}
(classification_only ? %w[classification] : %w[classification ranking]).each do |arm|
  dir = "#{output}/#{arm}"
  FileUtils.mkdir_p("#{dir}/checkpoints")
  args = ["#{output}/bin/learn", '--model', "#{output}/initial.nnue", '--examples', "#{output}/train.jsonl", '--test-examples', "#{output}/validation.jsonl", '--epochs=10', '--learning-rate=0.01', "--checkpoint-dir=#{dir}/checkpoints", '--output', "#{dir}/final.nnue"]
  args << (cost_ranking ? '--cost-ranking' : '--sibling-ranking') if arm == 'ranking'
  puts "#{arm}: training"
  seconds = run.call(args, "#{dir}/train.log")
  metrics[arm] = { 'seconds' => seconds, 'epochs' => [] }
  (0..10).each do |epoch|
    model = epoch.zero? ? "#{output}/initial.nnue" : "#{dir}/checkpoints/epoch#{format('%03d',epoch)}.nnue"
    prefix = "#{dir}/epoch#{format('%02d',epoch)}"
    result = { 'epoch' => epoch, 'model' => model }
    %w[train validation].each do |part|
      result[part] = score.call(model, part, "#{prefix}-#{part}-scores.jsonl")
      result[part+'-search'] = bench.call(model, part, "#{prefix}-#{part}-search.jsonl")
    end
    metrics[arm]['epochs'] << result
    write_json.call("#{output}/metrics.json",metrics)
    puts "#{arm} epoch #{epoch}: validation loss=#{result['validation']['loss']} DF-PN nodes=#{result['validation-search']['df_pn']['nodes']}"
  end
  best = metrics[arm]['epochs'].min_by do |r|
    next [r['validation']['per_role'].values.sum { |v| v['loss'] } / 2, r['epoch']] if classification_only
    baselines = metrics[arm]['epochs'].first['validation-search']
    bs = %w[df_pn eval].map { |e| r['validation-search'][e] }
    ratios = %w[df_pn eval].map { |e| r['validation-search'][e]['nodes'].to_f / baselines[e]['nodes'] }
    [bs.sum { |b| b['count']-b['correct'] }, bs.sum { |b| b['limits'] }, ratios.max, ratios.sum, r['epoch']]
  end
  metrics[arm]['selected_epoch'] = best['epoch']
  metrics[arm]['selected_model'] = best['model']
end
metrics['initial'] = { 'selected_epoch' => 0, 'selected_model' => "#{output}/initial.nnue" }
# Only after both models are selected is the final test read by scoring/search.
metrics.each do |arm,m|
  FileUtils.mkdir_p("#{output}/#{arm}")
  m['test'] = score.call(m['selected_model'], 'test', "#{output}/#{arm}/test-scores.jsonl")
  m['test-search'] = []
end
3.times do |repeat|
  arms = repeat.even? ? metrics.keys : metrics.keys.reverse
  arms.each do |arm|
    m = metrics[arm]
    m['test-search'] << bench.call(m['selected_model'], 'test', "#{output}/#{arm}/test-#{repeat}.jsonl")
  end
end
write_json.call("#{output}/metrics.json", metrics)
commands.close
puts "completed: #{output}/metrics.json"

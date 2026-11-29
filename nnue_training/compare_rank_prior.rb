#!/usr/bin/env ruby
# Fixed-model inference experiment; validation selects strength before final testing.
require 'json'
require 'digest'
require 'fileutils'
require 'shellwords'
abort 'usage: ruby nnue_training/compare_rank_prior.rb GROUPS.jsonl MODEL_OR_CHECKPOINT_DIR NEW_RESULT_DIR [reply-count]' unless (3..4).cover?(ARGV.length) && (ARGV[3].nil? || ARGV[3] == 'reply-count')
input, model, output, prior = ARGV
reply_count = prior == 'reply-count'
abort "already exists: #{output}" if File.exist?(output)
FileUtils.mkdir_p(output)
$stdout.sync = true
seed = 'rank-prior-v1'
groups = File.foreach(input).map { |line| JSON.parse(line) }
parents = Array.new(groups.length) { |i| i }
find = lambda do |i|
  parents[i] = parents[parents[i]] while parents[i] != parents[parents[i]]
  parents[i]
end
owners = {}
groups.each_with_index do |g,i|
  keys = ["source:#{g.fetch('source_id')}"] + ([g]+g.fetch('children')).map { |c| "features:#{c.fetch('features').join(',')}" }
  keys.each do |key|
    if owners.key?(key)
      a,b = find.call(i),find.call(owners[key])
      parents[[a,b].max] = [a,b].min
    else
      owners[key] = i
    end
  end
end
parts = { 'validation' => [], 'test' => [] }
groups.each_index.group_by { |i| find.call(i) }.each_value do |indices|
  family = indices.map { |i| groups[i].fetch('source_id') }.min
  name = Digest::SHA384.hexdigest("#{seed}:#{family}").to_i(16).even? ? 'validation' : 'test'
  parts[name].concat(indices.map { |i| groups[i] })
end
write_json = ->(path,obj) { File.write(path,JSON.pretty_generate(obj)+"\n") }
write_lines = ->(path,rows) { File.write(path,rows.map { |r| JSON.generate(r) }.join("\n")+"\n") }
features = ->(gs) { gs.flat_map { |g| ([g]+g['children']).map { |c| c['features'] } }.uniq }
audit = { 'source_overlap' => (parts['validation'].map { |g| g['source_id'] } & parts['test'].map { |g| g['source_id'] }).length,
          'canonical_feature_overlap' => (features.call(parts['validation']) & features.call(parts['test'])).length, 'splits' => {} }
abort 'split overlap' unless audit['source_overlap'].zero? && audit['canonical_feature_overlap'].zero?
parts.each do |name,gs|
  candidates = gs.filter_map do |g|
    next unless g['role'] == 'attacker'
    cs = g['children']
    label = if cs.any? { |c| c['label'] == 1 }
      'mate'
    elsif cs.length == g['total_moves'] && cs.all? { |c| c['label'] == 0 }
      'nomate'
    end
    next if label.nil?
    { 'id' => g['id'], 'sfen' => g['sfen'], 'expected' => label }
  end
  per_label = name == 'validation' ? 128 : 256
  selected = %w[mate nomate].flat_map do |label|
    available = candidates.select { |c| c['expected'] == label }.sort_by { |c| Digest::SHA384.hexdigest("#{seed}:sample:#{c['id']}") }
    abort "need #{per_label} #{label} parents in #{name}, have #{available.length}" if available.length < per_label
    available.first(per_label)
  end
  write_lines.call("#{output}/#{name}.jsonl",selected)
  audit['splits'][name] = { parents: gs.length, resolved: candidates.length, count: selected.length, mate: per_label, nomate: per_label }
end
write_json.call("#{output}/split-audit.json",audit)
# A checkpoint directory compares all candidates before opening the final test.
models = if File.directory?(model)
  Dir["#{model}/**/checkpoints/epoch*.nnue"].sort
else
  [model]
end
abort 'no candidate models' if models.empty?
FileUtils.mkdir_p("#{output}/models")
paths = models.each_with_index.to_h do |path,i|
  id = format('model%03d',i)
  dest = "#{output}/models/#{id}.nnue"
  FileUtils.cp(path,dest)
  [id,{ 'source'=>path, 'path'=>dest }]
end
FileUtils.cp('target/release/benchmark_harness',"#{output}/benchmark_harness")
FileUtils.cp(__FILE__,"#{output}/protocol.rb")
sha = ->(p) { Digest::SHA384.file(p).hexdigest }
strengths = reply_count ? [0,5,10,25,50,75,100] : [5,10,25,50,75,100]
manifest = { reply_count_prior: reply_count, seed: seed, strengths: [0]+strengths, selection: 'validation errors, limits, worst DF-PN/eval node ratio to strength 0, sum of ratios, strength, model ID', validation_repeats: 1, test_repeats: 5,
  models: paths.transform_values { |r| r.merge('sha384'=>sha.call(r['path'])) }, groups_sha384: sha.call(input), binary_sha384: sha.call("#{output}/benchmark_harness"),
  data_sha384: %w[validation test].to_h { |part| [part,sha.call("#{output}/#{part}.jsonl")] },
  source_sha384: %w[mate_solver/src/move_ordering.rs benchmark_harness/src/main.rs nnue_training/compare_rank_prior.rb].to_h { |p| [p,sha.call(p)] } }
write_json.call("#{output}/manifest.json",manifest)
commands = File.open("#{output}/commands.sh",'w')
commands.puts('#!/bin/sh','set -eu','# Run from the repository root.')
bench = lambda do |part,id,strength,repeat,with_prior|
  path = "#{output}/#{part}-#{id}-strength#{strength}-#{repeat}.jsonl"
  args = ["#{output}/benchmark_harness",'run','--strict','--move-ordering=nnue-model',"--nnue-model=#{paths.fetch(id)['path']}", "--nnue-ordering-strength=#{strength}",'--max-positions=20000',"#{output}/#{part}.jsonl"]
  args.insert(2, '--nnue-reply-count-prior') if with_prior
  commands.puts("#{args.shelljoin} > #{path.shellescape} 2> #{(path+'.log').shellescape}");commands.flush
  abort "benchmark failed: #{path}.log" unless system(*args,out:path,err:path+'.log')
  records = File.foreach(path).map { |l| JSON.parse(l) }
  abort "benchmark error: #{path}" if records.any? { |r| r['type']=='error' }
  %w[df_pn eval].to_h do |e|
    rs = records.select { |r| r['type']=='result' && r['evaluator']==e }
    abort "incomplete benchmark: #{path}" unless rs.length==audit['splits'][part][:count]
    [e, { 'count'=>rs.length,'correct'=>rs.count { |r| r['correct'] },'limits'=>rs.count { |r| r['limit_reached'] },'nodes'=>rs.sum { |r| r['positions_inspected'] },'ms'=>rs.sum { |r| r['elapsed_ms'] } }]
  end
end
metrics = { 'validation'=>[], 'test'=>{} }
base_id = paths.keys.first
baseline = bench.call('validation',base_id,0,'baseline',false)
metrics['validation'] << { 'model'=>base_id, 'strength'=>0, 'reply_count'=>false, 'result'=>baseline }
paths.each_key do |id|
  strengths.each do |strength|
    result = bench.call('validation',id,strength,0,reply_count)
    metrics['validation'] << { 'model'=>id,'strength'=>strength,'reply_count'=>reply_count,'result'=>result }
    write_json.call("#{output}/metrics.json",metrics)
    puts "validation #{id} strength=#{strength}: df_pn=#{result['df_pn']['nodes']} eval=#{result['eval']['nodes']}"
  end
end
selected = metrics['validation'].min_by do |r|
  bs = %w[df_pn eval].map { |e| r['result'][e] }
  ratios = %w[df_pn eval].map { |e| r['result'][e]['nodes'].to_f/baseline[e]['nodes'] }
  [bs.sum { |b| b['count']-b['correct'] },bs.sum { |b| b['limits'] },ratios.max,ratios.sum,r['strength'],r['model']]
end
metrics['selected'] = selected
write_json.call("#{output}/metrics.json",metrics)
puts "selected #{selected['model']} strength=#{selected['strength']}; now opening final test"
# The final test cannot choose another checkpoint or strength.
comparisons = { 'baseline'=>[base_id,0,false], 'selected'=>[selected['model'],selected['strength'],selected['reply_count']], 'global'=>[selected['model'],100,reply_count] }
comparisons.each_key { |name| metrics['test'][name] = [] }
5.times do |repeat|
  order = comparisons.keys.rotate(repeat)
  order.reverse! if repeat.odd?
  order.each do |name|
    id,strength,with_prior = comparisons[name]
    metrics['test'][name] << bench.call('test',id,strength,"#{name}-#{repeat}",with_prior)
    write_json.call("#{output}/metrics.json",metrics)
  end
end
commands.close
puts "completed: #{output}/metrics.json"

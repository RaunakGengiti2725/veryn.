# 1 parameter GET; 2 POST; 3 wrong method; 4 wrong path; 5 ambiguous;
# 6 dynamic path; 7 dynamic method; 8 lookalike; 9 mounted router.
require 'sinatra/base'
require 'net/http'
require 'faraday'

# The Sinatra parameter and the Rails literal both match /docs/new.
# Neither a block nor a Rails target string is a plain handler identifier.
class Docs < Sinatra::Base
  get '/docs/:id' do
    params[:id]
  end
end

Rails.application.routes.draw do
  post '/docs', to: 'docs#create'
  get '/docs/new', to: 'docs#new'
  scope '/api' do
    get '/list', to: 'docs#index'
  end
end

def calls(url, method, cache)
  Net::HTTP.get(URI('http://svc.invalid/docs/42?view=full'))
  Faraday.post('http://svc.invalid/docs')
  Faraday.post('http://svc.invalid/docs/42')
  Faraday.get('http://svc.invalid/Docs/42')
  Faraday.get('http://svc.invalid/docs/new')
  Faraday.get(url)
  Faraday.new.run_request(method, 'http://svc.invalid/docs', nil, {})
  cache.get('/docs')
end

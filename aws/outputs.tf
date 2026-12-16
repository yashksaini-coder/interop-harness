output "registry" {
  description = "Pass to peermatrix build --registry. peermatrix pushes to <registry>/peermatrix/<id>:<fingerprint>, which is why var.name stays peermatrix."
  value       = local.registry
}

output "results_bucket" {
  value = aws_s3_bucket.results.id
}

output "launch_template_id" {
  value = aws_launch_template.runner.id
}

output "start_trial_command" {
  description = "Starts one trial runner by hand. It stops itself when done, or after max_run_minutes."
  value       = "aws ec2 run-instances --region ${var.region} --launch-template LaunchTemplateId=${aws_launch_template.runner.id} --tag-specifications 'ResourceType=instance,Tags=[{Key=Name,Value=${var.name}-runner-trial},{Key=project,Value=peermatrix-interop},{Key=peermatrix-lane,Value=trial}]'"
}

output "results_command" {
  value = "aws s3 ls s3://${aws_s3_bucket.results.id}/results/ --recursive | tail"
}
